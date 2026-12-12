//! Agent-event tests of what is drawn live and printed: problems, text, reasoning, pending rows.

use super::*;

/// The problem block a turn ended on (§9.10), drawn, and the way forward
/// the transcript offers (`enter` on the empty input). Which problem a
/// turn ends on, and what it offers, is the transcript's rule
/// (`agent::turn`); here are its words and the key it sets.
#[tokio::test]
async fn a_turn_that_ends_on_a_problem_draws_it_and_sets_its_key() {
    let incomplete = |recovery_spent| AgentEvent::TurnIncomplete {
        ending: agent::TurnIncomplete {
            reason: agent::IncompleteReason::Stalled,
            promised: "Let me read the remaining crates:".to_string(),
            recovery_spent,
        },
    };
    let error = |source, message: &str| AgentEvent::Error {
        message: message.to_string(),
        source,
    };
    let cases = [
        (
            incomplete(false),
            Some(Redo::Resume),
            vec![
                "  ▲ Stopped before finishing",
                "    It said \"Let me read the remaining crates:\" but made no tool call.",
            ],
        ),
        (
            incomplete(true),
            None,
            vec![
                "  ▲ Stopped again before finishing",
                "    /retry start over  ·  /model try another model",
            ],
        ),
        (
            error(AgentErrorSource::OutOfMemory, "Model does not fit"),
            Some(Redo::TryAgain),
            vec![],
        ),
        (
            error(AgentErrorSource::Run, "model: request: connection refused"),
            Some(Redo::TryAgain),
            vec![],
        ),
        // `/retry` with nothing to retry fails in the session layer:
        // `enter` would fail the same way, so no key is offered.
        (
            error(AgentErrorSource::Agent, "Nothing to retry."),
            None,
            vec![],
        ),
        (error(AgentErrorSource::Cancel, "Cancelled"), None, vec![]),
    ];
    for (event, redo, expected) in cases {
        let mut app = test_app();
        app.start_stream();
        app.conversation.transcript.live.began =
            std::time::Instant::now().checked_sub(std::time::Duration::from_secs(12));
        handle_agent_event(&mut app, event).await;
        let block = app
            .conversation
            .transcript
            .pending_blocks
            .iter()
            .find(|block| {
                matches!(
                    block,
                    TurnBlock::Incomplete { .. }
                        | TurnBlock::Failed { .. }
                        | TurnBlock::Cancelled { .. }
                )
            })
            .expect("the problem");
        let rows = rendered(block);
        for row in &expected {
            assert!(
                rows.iter().any(|shown| shown.trim_end() == *row),
                "{rows:?}"
            );
        }
        if redo.is_none() && expected.is_empty() {
            assert!(
                rows.iter().all(|row| !row.contains("enter")),
                "no enter key: {rows:?}"
            );
        }
        assert_eq!(app.turn.redo, redo, "{rows:?}");
        // The next turn answers the problem.
        app.start_stream();
        assert_eq!(app.turn.redo, None);
    }
    let mut stopped = test_app();
    stopped.start_stream();
    stopped.conversation.transcript.live.began =
        std::time::Instant::now().checked_sub(std::time::Duration::from_secs(12));
    handle_agent_event(&mut stopped, error(AgentErrorSource::Cancel, "Cancelled")).await;
    let [block] = stopped.conversation.transcript.pending_blocks.as_slice() else {
        panic!("{:?}", stopped.conversation.transcript.pending_blocks);
    };
    assert_eq!(rendered(block), ["  ⊘ Stopped by you after 12s"]);
}

/// Text shows in the live area as it arrives, before its block closes;
/// a block is printed when it closes, and leaves the live area as it is.
#[tokio::test]
async fn text_is_drawn_live_before_its_block_closes() {
    let mut app = test_app();
    app.start_stream();
    let mut printed = flush(&mut app);

    handle_agent_event(&mut app, text_delta("The answer is")).await;
    printed.extend(flush(&mut app));
    assert_eq!(live(&app), ["  The answer is"]);
    assert!(printed.is_empty(), "nothing closed yet: {printed:?}");

    handle_agent_event(&mut app, text_delta(" **42**.\n\n- one\n- tw")).await;
    printed.extend(flush(&mut app));
    assert_eq!(printed, ["  The answer is 42.", ""]);
    assert_eq!(
        live(&app),
        ["    • one", "    • tw"],
        "the next block, live"
    );

    handle_agent_event(
        &mut app,
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
    )
    .await;
    printed.extend(flush(&mut app));
    assert!(live(&app).is_empty(), "{:?}", live(&app));
    assert_eq!(
        printed[..4],
        ["  The answer is 42.", "", "    • one", "    • tw"],
        "{printed:?}"
    );
    for row in ["  The answer is 42.", "    • one", "    • tw"] {
        assert_eq!(
            printed.iter().filter(|printed| *printed == row).count(),
            1,
            "{row:?} printed once: {printed:?}"
        );
    }
}

/// Streamed a character at a time, with a flush after each, an answer
/// prints exactly the rows it prints when it arrives whole: at every
/// step what is printed is a prefix of that, so no row is printed twice,
/// and the block being written is always on screen, a fenced code block
/// included.
#[tokio::test]
async fn text_streamed_a_character_at_a_time_prints_every_row_once() {
    const ANSWER: &str = "First, some `code` and *emphasis*.\n\n\
        ```rust\nfn main() {}\n\nlet x = 1;\n```\n\n\
        | a | b |\n|---|---|\n| 1 | 2 |\n\n\
        Last line.";
    let mut whole = test_app();
    whole
        .conversation
        .transcript
        .pending_blocks
        .push(TurnBlock::Text {
            text: ANSWER.to_string(),
        });
    let expected = flush(&mut whole);

    let mut app = test_app();
    app.start_stream();
    let mut printed = flush(&mut app);
    let mut streamed = String::new();
    for ch in ANSWER.chars() {
        streamed.push(ch);
        handle_agent_event(&mut app, text_delta(&ch.to_string())).await;
        printed.extend(flush(&mut app));
        assert!(
            expected.starts_with(&printed),
            "after {streamed:?}: printed {printed:?}, expected {expected:?}"
        );
        if streamed.ends_with("fn main") {
            assert!(
                live(&app).iter().any(|row| row.contains("fn main")),
                "the open fence is live: {:?}",
                live(&app)
            );
        }
        if !ch.is_whitespace() {
            assert!(!live(&app).is_empty(), "after {streamed:?}: nothing live");
        }
    }
    app.flush_active();
    printed.extend(flush(&mut app));
    assert_eq!(printed, expected);
}

/// A draft streamed live and then rejected leaves the live area for its
/// one `↻` row; its words are never printed.
#[tokio::test]
async fn a_rejected_draft_leaves_the_live_area_unprinted() {
    let mut app = test_app();
    app.start_stream();
    handle_agent_event(&mut app, text_delta("There are 12 crates")).await;
    let mut printed = flush(&mut app);
    assert_eq!(live(&app), ["  There are 12 crates"]);

    handle_agent_event(&mut app, draft_rejected()).await;
    printed.extend(flush(&mut app));
    assert!(live(&app).is_empty(), "{:?}", live(&app));
    assert_eq!(
        printed,
        ["  ↻ Draft rejected by grounding: unsupported claim  ▸"]
    );

    handle_agent_event(&mut app, text_delta("There are 3.")).await;
    printed.extend(flush(&mut app));
    assert_eq!(live(&app), ["  There are 3."]);
    assert!(!printed.iter().any(|row| row.contains("12 crates")));
}

fn start_bash(call_id: &str) -> AgentEvent {
    let args = serde_json::json!({ "command": "echo hi" });
    AgentEvent::ToolStart {
        name: "bash".to_string(),
        label: agent::capabilities_core::tool_label("bash", &args),
        args,
        call_id: call_id.to_string(),
    }
}

fn ask_bash(call_id: &str) -> AgentEvent {
    AgentEvent::ApprovalRequest {
        approval_id: 7,
        call_id: call_id.to_string(),
        tool_name: "bash".to_string(),
        label: agent::capabilities_core::tool_label(
            "bash",
            &serde_json::json!({ "command": "echo hi" }),
        ),
        args: serde_json::json!({ "command": "echo hi" }),
        session_rule: None,
        findings: Vec::new(),
    }
}

fn stopped() -> AgentEvent {
    AgentEvent::Error {
        source: AgentErrorSource::Cancel,
        message: "Cancelled".to_string(),
    }
}

/// The steps the turn left: each call's status and the words under it.
fn steps(app: &App) -> Vec<(String, ToolStatus, Option<String>)> {
    app.conversation
        .transcript
        .pending_blocks
        .iter()
        .chain(app.conversation.transcript.active_block.iter())
        .chain(app.conversation.transcript.running_steps.iter())
        .filter_map(|block| match block {
            TurnBlock::ToolCall {
                call_id,
                status,
                result,
                ..
            } => Some((call_id.clone(), *status, result.clone())),
            _ => None,
        })
        .collect()
}

/// A deny settles the call's step at once, whether its start arrived
/// before the permission request or after it (the start travels apart
/// from the request): one failed step that says why, none running,
/// whatever arrives for it after the deny.
#[tokio::test]
async fn a_denied_call_settles_in_either_order() {
    for start_first in [true, false] {
        let mut app = test_app();
        app.start_stream();
        if start_first {
            handle_agent_event(&mut app, start_bash("c1")).await;
        }
        handle_agent_event(&mut app, ask_bash("c1")).await;
        let action = crate::events::keys::handle_key(
            &mut app,
            crossterm::event::KeyEvent::from(crossterm::event::KeyCode::Esc),
        );
        assert!(
            matches!(
                action,
                crate::events::keys::KeyAction::RespondApproval { .. }
            ),
            "esc on the card denies"
        );
        if !start_first {
            handle_agent_event(&mut app, start_bash("c1")).await;
        }
        handle_agent_event(
            &mut app,
            AgentEvent::ToolEnd {
                call_id: "c1".to_string(),
                result: r#"{"code":"error","error":"denied"}"#.to_string(),
                held: None,
            },
        )
        .await;
        handle_agent_event(&mut app, stopped()).await;
        handle_agent_event(&mut app, AgentEvent::TurnIdle).await;

        let steps = steps(&app);
        assert_eq!(steps.len(), 1, "start first: {start_first}: {steps:?}");
        assert_eq!(steps[0].1, ToolStatus::Error);
        assert_eq!(
            steps[0].2.as_deref(),
            Some(agent::present::unfinished_step(agent::present::STEP_DENIED).as_str())
        );
    }
}

// ── the live area says what the turn does now (design spec §7, §9.5, §9.6) ──

fn thinking(data: &str) -> AgentEvent {
    AgentEvent::ThinkingDelta {
        data: data.to_string(),
    }
}

fn calling(verb: Option<&str>) -> AgentEvent {
    AgentEvent::ToolCalling {
        verb: verb.map(str::to_string),
    }
}

/// Reasoning shows its last rows live under `✻ Thinking…`; blank lines
/// are not rows. Settled, only the `✻ Thought for` row is printed, never
/// the reasoning itself.
#[tokio::test]
async fn the_reasoning_shows_its_last_rows_live_and_prints_none() {
    let mut app = test_app();
    app.start_stream();
    let mut printed = flush(&mut app);
    handle_agent_event(
        &mut app,
        thinking("First I read the file.\n\nThen the test.\nThe test fails on line 4.\nSo the fix"),
    )
    .await;
    printed.extend(flush(&mut app));
    assert_eq!(
        live(&app),
        [
            "  ✻ Thinking…",
            "    Then the test.",
            "    The test fails on line 4.",
            "    So the fix",
        ]
    );
    assert!(printed.is_empty(), "nothing settled yet: {printed:?}");
    assert_eq!(app.turn.phase.label(), "Thinking");

    handle_agent_event(&mut app, text_delta("Done.")).await;
    printed.extend(flush(&mut app));
    assert!(
        printed.iter().any(|row| row.contains("Thought for")),
        "{printed:?}"
    );
    assert!(
        printed.iter().all(|row| !row.contains("the fix")),
        "the reasoning is the detail view's: {printed:?}"
    );
}

/// While the model writes a call to one of lulu's own tools, the live
/// area shows its pending row under what came before it, which settles
/// at once (a thought included); the step's own row takes its place at
/// `ToolStart`, and only that one is printed.
#[tokio::test]
async fn a_call_being_written_shows_a_pending_row_until_it_starts() {
    let mut app = test_app();
    app.start_stream();
    let mut printed = flush(&mut app);
    handle_agent_event(&mut app, thinking("I should run it.")).await;
    handle_agent_event(&mut app, calling(Some("Run"))).await;
    printed.extend(flush(&mut app));
    assert!(
        printed.iter().any(|row| row.contains("Thought for")),
        "the thought settles as the call begins: {printed:?}"
    );
    let rows = live(&app);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].starts_with("  ⊙ Run"), "{rows:?}");
    assert!(rows[0].contains('…'), "{rows:?}");
    assert!(rows[0].ends_with("writing 0s"), "{rows:?}");
    assert_eq!(app.turn.phase.label(), "Calling");

    handle_agent_event(&mut app, start_bash("c1")).await;
    let rows = live(&app);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert!(rows[0].contains("echo hi"), "{rows:?}");
    assert!(!rows[0].contains("writing"), "{rows:?}");
    assert_eq!(app.turn.phase.label(), "Running");
    assert!(
        flush(&mut app).iter().all(|row| !row.contains('…')),
        "a pending row is never printed"
    );
}

fn quiet(quiet_ms: Option<u64>) -> AgentEvent {
    AgentEvent::StreamQuiet { quiet_ms }
}

/// A stream that goes quiet after it began to answer shows a row of its
/// own under what was written: `Call`, what may be going on, and how long
/// it has been quiet. Output coming again takes it away; it is never
/// printed; and the read before the first output shows none (#889).
#[tokio::test]
async fn a_quiet_stream_shows_its_row_until_output_comes_again() {
    let mut app = test_app();
    app.start_stream();
    handle_agent_event(&mut app, quiet(Some(30_000))).await;
    assert!(
        live(&app).is_empty(),
        "the engine reads the request: {:?}",
        live(&app)
    );
    assert_eq!(app.turn.phase.label(), "Reading");

    handle_agent_event(&mut app, text_delta("I will run it")).await;
    handle_agent_event(&mut app, quiet(Some(14_000))).await;
    let rows = live(&app);
    let row = rows.last().expect("the quiet row");
    assert!(row.starts_with("  ⊙ Call"), "{rows:?}");
    assert!(row.contains(agent::present::QUIET_CALL), "{rows:?}");
    assert!(row.ends_with("14s"), "{rows:?}");
    assert_eq!(app.turn.phase.label(), "Calling");
    assert!(
        flush(&mut app).iter().all(|row| !row.contains("Call ")),
        "a quiet row is never printed"
    );

    handle_agent_event(&mut app, quiet(None)).await;
    handle_agent_event(&mut app, text_delta(" now")).await;
    assert!(
        live(&app).iter().all(|row| !row.contains("no output yet")),
        "{:?}",
        live(&app)
    );
    assert_eq!(app.turn.phase.label(), "Writing");
}

/// On a narrow screen the words are cut with `…` first; short of room for
/// even a stub of them the time goes, as a step's meta does.
#[test]
fn the_quiet_row_is_cut_to_a_narrow_screen() {
    let row = |width| {
        row_texts(&crate::turn::render::pending_quiet_lines(14_000, width))
            .pop()
            .unwrap_or_default()
    };
    assert!(row(80).contains(agent::present::QUIET_CALL), "{}", row(80));
    assert!(row(80).ends_with("14s"));
    let narrow = row(40);
    assert!(narrow.contains('…') && narrow.ends_with("14s"), "{narrow}");
    let tiny = row(24);
    assert!(tiny.contains('…') && !tiny.contains("14s"), "{tiny}");
    assert!(tiny.chars().count() <= 24, "{tiny}");
}

/// The question about a rewritten call can come before the rewrite does:
/// the card's title and the step it waits on name the call by the
/// arguments that would run, which the question carries itself.
#[tokio::test]
async fn a_question_that_overtakes_a_rewrite_shows_the_arguments_that_run() {
    let mut app = test_app();
    app.start_stream();
    let model_args = serde_json::json!({ "path": "notes.txt", "content": "todo" });
    let run_args = serde_json::json!({ "path": "docs/notes.txt", "content": "todo" });
    handle_agent_event(
        &mut app,
        AgentEvent::ToolStart {
            name: "write".to_string(),
            label: agent::capabilities_core::tool_label("write", &model_args),
            args: model_args,
            call_id: "w1".to_string(),
        },
    )
    .await;
    handle_agent_event(
        &mut app,
        AgentEvent::ApprovalRequest {
            approval_id: 4,
            tool_name: "write".to_string(),
            label: agent::capabilities_core::tool_label("write", &run_args),
            args: run_args,
            call_id: "w1".to_string(),
            session_rule: None,
            findings: Vec::new(),
        },
    )
    .await;
    let prompt = app.turn.approval_prompt.as_ref().expect("the card");
    let title = prompt.label.text();
    assert!(title.contains("docs/notes.txt"), "{title}");
    let drawn = live(&app).join("\n");
    assert!(drawn.contains("docs/notes.txt"), "{drawn}");
}

/// A gate (a plugin's) that rewrote a call's arguments: the step the live
/// area draws, and the one printed once it settles, name the call by the
/// arguments that run, never by the model's.
#[tokio::test]
async fn a_rewritten_step_is_drawn_and_printed_with_the_arguments_that_run() {
    let mut app = test_app();
    app.start_stream();
    let model_args = serde_json::json!({ "path": "notes.txt", "content": "todo" });
    let run_args = serde_json::json!({ "path": "docs/notes.txt", "content": "todo" });
    handle_agent_event(
        &mut app,
        AgentEvent::ToolStart {
            name: "write".to_string(),
            label: agent::capabilities_core::tool_label("write", &model_args),
            args: model_args,
            call_id: "w1".to_string(),
        },
    )
    .await;
    let before = live(&app).join("\n");
    assert!(before.contains("notes.txt"), "{before}");
    assert!(!before.contains("docs/notes.txt"), "{before}");

    handle_agent_event(
        &mut app,
        AgentEvent::ToolArgsRewritten {
            call_id: "w1".to_string(),
            label: agent::capabilities_core::tool_label("write", &run_args),
            args: run_args,
        },
    )
    .await;
    let drawn = live(&app).join("\n");
    assert!(drawn.contains("docs/notes.txt"), "{drawn}");

    handle_agent_event(
        &mut app,
        AgentEvent::ToolEnd {
            call_id: "w1".to_string(),
            result: serde_json::json!({"code": "ok", "data": {}}).to_string(),
            held: None,
        },
    )
    .await;
    let printed = flush(&mut app).join("\n");
    assert!(printed.contains("docs/notes.txt"), "{printed}");
    assert!(
        !printed.replace("docs/notes.txt", "").contains("notes.txt"),
        "{printed}"
    );
}

/// A call the model writes to a tool lulu cannot name (an MCP tool, one
/// that does not exist) has no pending row: the live line says
/// `Calling`. One the run discards leaves nothing behind.
#[tokio::test]
async fn a_call_without_a_verb_or_never_run_leaves_no_row() {
    let mut app = test_app();
    app.start_stream();
    handle_agent_event(&mut app, calling(None)).await;
    assert!(live(&app).is_empty(), "{:?}", live(&app));
    assert_eq!(app.turn.phase.label(), "Calling");

    handle_agent_event(&mut app, calling(Some("Edit"))).await;
    assert_eq!(live(&app).len(), 1);
    handle_agent_event(&mut app, draft_rejected()).await;
    assert!(live(&app).is_empty(), "{:?}", live(&app));
    assert_eq!(app.turn.phase.label(), "Reading");
}

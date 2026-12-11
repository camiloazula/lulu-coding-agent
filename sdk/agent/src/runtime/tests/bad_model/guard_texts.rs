//! The run loop's guards tell the model what is true and classify what it
//! did the way it did it. Measured on a local model over 35 trials: a `cat >
//! f << 'EOF'` was counted as a read (told "this command only reads files",
//! no reset of the repeat guard, so a rewritten program run again was
//! refused), a refusal said "made 2 times" of a call that ran once and gave
//! nothing back, a write of the same bytes again counted as a change, a
//! placeholder invited a re-run the repeat guard refused, a stall could be
//! nudged once a run, and lists of tools named tools the request did not
//! offer. Each test below plays the habit through the real run loop and the
//! real io tools.
#![expect(clippy::min_ident_chars, reason = "one-letter names predate the rule")]

use super::*;

/// The tool result answering `call_id` in `messages`.
fn result_of(messages: &[Message], call_id: &str) -> String {
    messages
        .iter()
        .flat_map(|m| &m.parts)
        .find_map(|part| match part {
            Part::ToolResult {
                call_id: id,
                content,
            } if id == call_id => Some(content.to_string()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no result for {call_id}"))
}

fn bash_args(command: &str) -> String {
    serde_json::json!({ "command": command }).to_string()
}

fn write_args(path: &str, content: &str) -> String {
    serde_json::json!({ "path": path, "content": content }).to_string()
}

/// The tool names a request advertised, as a message to the model lists them.
fn advertised(request: &CompletionRequest) -> String {
    request
        .tools
        .iter()
        .map(|tool| tool.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

// ── A: a shell line that writes a file is not a read ─────────────────────

/// A program written with a heredoc, run, rewritten with a heredoc and run
/// by the SAME line again: the second run executes. The trial this is from
/// was refused three times with "the result will not change" and ended. The
/// writes were not told they "only read files", and gathered nothing.
#[tokio::test]
async fn a_program_rewritten_with_a_heredoc_runs_again_by_the_same_line() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let first = "cat > prog.sh << 'EOF'\necho first\nexit 3\nEOF";
    let second = "cat > prog.sh << 'EOF'\necho second\nEOF";
    let model = ScriptedModel::new(vec![
        call_turn("w1", "bash", &bash_args(first)),
        call_turn("p1", "bash", &bash_args("sh prog.sh")),
        call_turn("w2", "bash", &bash_args(second)),
        call_turn("p2", "bash", &bash_args("sh prog.sh")),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run(ctx, "write the program, run it, fix it, run it", &[])
        .await
        .expect("the run ends");

    let first_run = result_of(&result.new_messages, "p1");
    assert!(
        first_run.contains("first") && first_run.contains("\"exit\":3"),
        "{first_run}"
    );
    let second_run = result_of(&result.new_messages, "p2");
    assert!(
        second_run.contains("second"),
        "the line ran again: {second_run}"
    );
    assert!(!repeated(&second_run), "{second_run}");
    // A write is not told it only reads.
    for write in ["w1", "w2"] {
        let body = result_of(&result.new_messages, write);
        assert!(!body.contains("inspection_hint"), "{body}");
        assert!(!body.contains("only reads"), "{body}");
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("prog.sh")).unwrap(),
        "echo second\n"
    );
}

/// A heredoc write gathers nothing and restarts the streak: a streak at the
/// limit, a write by `cat >`, and the same reads again all run, where without
/// the restart the first of them is refused. Counted as a read it would have
/// brought nothing and the streak would never have restarted.
#[tokio::test]
async fn a_heredoc_write_restarts_the_no_progress_streak_and_adds_none() {
    let (dir, ctx) = seen_workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let limit = NO_PROGRESS_LIMIT as usize;
    let mut turns = stuck_turns("read", limit);
    turns.push(call_turn(
        "w",
        "bash",
        &bash_args("cat > out.txt << 'EOF'\nso far\nEOF"),
    ));
    turns.extend((limit..2 * limit).map(|i| reread("read", i)));
    turns.push(text_turn("done"));

    let result = runner(ScriptedModel::new(turns), &dir)
        .run(ctx, "read everything", &[])
        .await
        .expect("the run ends");

    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 2 * limit + 2);
    assert!(
        results
            .iter()
            .all(|body| !body.contains("found nothing new")),
        "no read was refused: {results:?}"
    );
    assert_eq!(
        std::fs::read_to_string(dir.path().join("out.txt")).unwrap(),
        "so far\n"
    );
}

// ── B: the repeat guard says what happened, and gives the result back ────

/// An identical read is refused, and the refusal gives back what the first one
/// returned, so a model that needs that number does not ask again.
#[tokio::test]
async fn an_identical_read_is_refused_with_the_earlier_summary() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("notes.md")),
        call_turn("r2", "read", &read_args("notes.md")),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run(ctx, "read notes.md twice", &[])
        .await
        .expect("the run ends");

    assert!(result_of(&result.new_messages, "r1").contains("alpha-marker"));
    assert_eq!(
        result_of(&result.new_messages, "r2"),
        serde_json::json!({
            "code": "error",
            "error": "repeated call: you already made this exact `read` call and nothing has \
                      changed since, so it was not run again. Its result was: FILE notes.md \
                      (lines 1-1 of 1). Use that, or make a different call."
        })
        .to_string()
    );
}

/// For `bash` the earlier result is `exit=N: first line of output`.
#[tokio::test]
async fn a_repeated_command_is_refused_with_its_exit_and_first_line() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("l1", "bash", &bash_args("ls")),
        call_turn("l2", "bash", &bash_args("ls")),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run(ctx, "list the files twice", &[])
        .await
        .expect("the run ends");

    assert_eq!(
        result_of(&result.new_messages, "l2"),
        serde_json::json!({
            "code": "error",
            "error": "repeated call: you already made this exact `bash` call and nothing has \
                      changed since, so it was not run again. Its result was: exit=0: \
                      notes.md. Use that, or make a different call."
        })
        .to_string()
    );
}

/// A `write` of the bytes the file already holds changes nothing: the io tool
/// says so, the file is not touched, the read the model made before it still
/// stands, and the same write again is refused as a repeat, with the result
/// it got. 47 identical writes of one file were a trial.
#[tokio::test]
async fn an_identical_write_is_unchanged_and_the_same_write_again_is_a_repeat() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let before = std::fs::metadata(dir.path().join("notes.md"))
        .unwrap()
        .modified()
        .unwrap();
    let write = write_args("notes.md", "alpha-marker\n");
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("notes.md")),
        call_turn("w1", "write", &write),
        call_turn("w2", "write", &write),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run(ctx, "write notes.md as it is", &[])
        .await
        .expect("the run ends");

    let unchanged = result_of(&result.new_messages, "w1");
    let envelope: serde_json::Value = serde_json::from_str(&unchanged).unwrap();
    assert_eq!(envelope["code"], "ok");
    assert_eq!(
        envelope["summary"],
        "UNCHANGED notes.md: it already has exactly this content"
    );
    assert_eq!(envelope["data"]["created"], false, "{unchanged}");
    assert_eq!(
        result_of(&result.new_messages, "w2"),
        serde_json::json!({
            "code": "error",
            "error": "repeated call: you already made this exact `write` call and nothing has \
                      changed since, so it was not run again. Its result was: UNCHANGED \
                      notes.md: it already has exactly this content. Use that, or make a \
                      different call."
        })
        .to_string()
    );
    // It changed nothing: not the file, and not the read of it.
    assert_eq!(
        std::fs::metadata(dir.path().join("notes.md"))
            .unwrap()
            .modified()
            .unwrap(),
        before
    );
    assert!(
        result_of(&result.new_messages, "r1").contains("alpha-marker"),
        "the read is not superseded by a write that changed nothing"
    );
}

/// An unchanged write is no change for the streak either: it does not start
/// it over, and a read of what the model had read is still refused.
#[tokio::test]
async fn an_identical_write_does_not_restart_the_no_progress_streak() {
    let (dir, ctx) = seen_workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let limit = NO_PROGRESS_LIMIT as usize;
    let mut turns = stuck_turns("read", limit);
    turns.push(call_turn("w", "write", &write_args(SEEN, &seen_body())));
    turns.push(reread("read", limit));
    turns.push(text_turn("done"));

    let result = runner(ScriptedModel::new(turns), &dir)
        .run(ctx, "read all of it", &[])
        .await
        .expect("the run ends");

    assert!(result_of(&result.new_messages, "w").contains("UNCHANGED"));
    assert!(
        result_of(&result.new_messages, &format!("rr{limit}")).contains("you already have this"),
        "the unchanged write did not restart the streak"
    );
}

/// The notice is given once a streak, and a change starts the next one: five
/// rereads, a real write, a new look and five rereads is two notices, one in
/// each streak.
#[tokio::test]
async fn the_notice_comes_again_in_the_streak_a_change_starts() {
    let (dir, ctx) = seen_workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let at = NO_PROGRESS_NOTICE_AT as usize;
    let mut turns = stuck_turns("read", at);
    turns.push(call_turn("w", "write", &write_args("new.md", "new\n")));
    turns.push(call_turn("look2", "read", &read_args(SEEN)));
    turns.extend((at..2 * at).map(|i| reread("read", i)));
    turns.push(text_turn("done"));
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    runner(model, &dir)
        .run(ctx, "read it all", &[])
        .await
        .expect("the run ends");

    // The request that follows the fifth call with nothing new carries the
    // first notice (the history keeps it), and the one that follows the fifth
    // after the write carries a second.
    let requests = requests.lock().unwrap();
    let held: Vec<usize> = requests.iter().map(notices_in).collect();
    let mut expected = vec![0; at + 1];
    expected.extend(vec![1; at + 2]);
    expected.push(2);
    assert_eq!(held, expected);
}

// ── B: a result shed from the request is forgotten ───────────────────────

/// The call is sent again after its result was shed, and it runs.
fn sent_again_runs(body: &str) {
    assert!(body.contains("note 1 line 00"), "it ran: {body}");
    assert!(!repeated(body), "{body}");
}

/// A server that refuses a request as too large: the run sheds every old
/// tool result and sends again. The stub says to re-run the tool, and the
/// re-run runs; the repeat guard no longer counts the call.
#[tokio::test]
async fn a_call_shed_after_an_overflow_runs_again() {
    fn overflow() -> model::ModelError {
        model::ModelError::ContextOverflow { window: None }
    }
    let (files, _) = four_reads();
    let (dir, ctx) = workspace_of(&files);
    let model = ScriptedModel::new(vec![
        call_turn("r0", "read", &read_args("note1.md")),
        text_turn("unused: the failing call consumes this turn"),
        call_turn("r1", "read", &read_args("note1.md")),
        text_turn("done"),
    ])
    .erroring(1, overflow);

    let result = runner(model, &dir)
        .run_with_events(ctx, "read note1", &[], None)
        .await
        .expect("an overflow sheds and recovers");

    assert_eq!(result.end, RunEnd::Output("done".into()));
    sent_again_runs(&result_of(&result.new_messages, "r1"));
}

/// A server that read far less than was sent cut the conversation: old tool
/// output is shed, and the call whose result it was runs again when sent.
#[tokio::test]
async fn a_call_shed_after_a_silent_cut_runs_again() {
    let (files, _) = four_reads();
    let (dir, ctx) = workspace_of(&files);
    let model = ScriptedModel::new(vec![
        call_turn("r0", "read", &read_args("note1.md")),
        call_turn("r-other", "read", &read_args("note2.md")),
        call_turn("r1", "read", &read_args("note1.md")),
        text_turn("done"),
    ])
    .reporting(&[(0, 1.0), (1, 0.3)]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_with_events(ctx, "read note1", &[], None)
        .await
        .expect("the run ends");

    assert!(stubbed(&requests.lock().unwrap()[2]), "the cut shed it");
    sent_again_runs(&result_of(&result.new_messages, "r1"));
}

/// The requests a turn that ends by the refused streak makes after it: the one
/// that asks for the model's report, and the one after the call it made anyway
/// was held (`final_report`).
const REPORT_REQUEST: usize = 2;

/// The most requests a model that re-runs a call every time it sees a stub may
/// cost: its first call, the free re-run, the three refused repeats the streak
/// allows, and the requests for its report.
const REREAD_REQUESTS: usize = 2 + REFUSED_CALL_STREAK_LIMIT as usize + REPORT_REQUEST;

/// A model with a window too small for a result re-runs the call every time it
/// sees a stub. The first shed forgives it once; the second re-run's result is
/// shed too, kept in the repeat guard and stubbed with the words that say to
/// ask for less, so the third try is refused as any repeat is and the refused
/// streak ends the run: five requests, not the iteration cap (it used to end
/// there, after about five).
#[tokio::test]
async fn a_model_that_rereads_a_shed_result_every_time_ends_by_the_refused_streak() {
    let (files, _) = four_reads();
    let (dir, ctx) = workspace_of(&files);
    let turns: Vec<_> = (0..20)
        .map(|i| call_turn(&format!("r{i}"), "read", &read_args("note1.md")))
        .collect();
    // Every response after the first reports far less than was sent: a cut,
    // which sheds every old result.
    let cut: Vec<(u32, f64)> = (1..20).map(|call| (call, 0.3)).collect();
    let model = ScriptedModel::new(turns).reporting(&[&[(0, 1.0)], cut.as_slice()].concat());
    let requests = model.requests.clone();

    let (mut rx, handle) = runner(model, &dir).run_stream(ctx, "read note1", vec![]);
    let mut events = Vec::new();
    while let Some(event) = rx.recv().await {
        events.push(event);
    }
    let _ = handle.await;

    assert!(
        ended_by_the_refused_streak(&events),
        "the refused streak ends the run"
    );
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), REREAD_REQUESTS, "{}", requests.len());
    // The run: two real reads, then refusals.
    let results: Vec<String> = events
        .iter()
        .filter_map(|event| match event {
            RunEvent::ToolEnd { result, .. } => Some(result.clone()),
            _ => None,
        })
        .collect();
    assert!(results[0].contains("note 1 line 00"), "{}", results[0]);
    assert!(results[1].contains("note 1 line 00"), "the free re-run");
    assert!(
        results[2..].iter().all(|body| repeated(body)),
        "{results:?}"
    );
    // The stubs: the first says to re-run, the later one to ask for less.
    let stub_texts: Vec<String> = requests
        .last()
        .unwrap()
        .messages
        .iter()
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::ToolResult { content, .. } if content.starts_with('[') => {
                Some(content.to_string())
            }
            _ => None,
        })
        .collect();
    assert!(
        stub_texts
            .iter()
            .any(|stub| stub.starts_with("[earlier tool output elided")),
        "{stub_texts:?}"
    );
    assert!(
        stub_texts.iter().any(|stub| stub
            == "[tool output elided again: it does not fit the context window. Ask for less: a \
                line range, a narrower path or a filter]"),
        "{stub_texts:?}"
    );
}

/// The same bound for a read-only tool that is no gathering tool, which has no
/// no-progress streak to end it: its re-run too is free once.
#[tokio::test]
async fn a_read_only_tool_rerun_after_every_shed_is_refused_after_one_free_rerun() {
    use std::sync::atomic::{AtomicU32, Ordering};
    let ran = Arc::new(AtomicU32::new(0));
    let lookup = Tool::from_def(
        ToolDef::new(
            "lookup",
            "a big lookup",
            serde_json::json!({"type": "object"}),
        ),
        |deps: Arc<AtomicU32>, _args| {
            Box::pin(async move {
                deps.fetch_add(1, Ordering::SeqCst);
                Ok(format!(
                    "{{\"code\":\"ok\",\"summary\":\"big\",\"data\":\"{}\"}}",
                    "x".repeat(4000)
                ))
            })
        },
    )
    .read_only();
    let turns: Vec<_> = (0..20)
        .map(|i| call_turn(&format!("l{i}"), "lookup", "{}"))
        .collect();
    let cut: Vec<(u32, f64)> = (1..20).map(|call| (call, 0.3)).collect();
    let model = ScriptedModel::new(turns).reporting(&[&[(0, 1.0)], cut.as_slice()].concat());
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<Arc<AtomicU32>, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(lookup)
            .max_iterations(50)
            .build()
            .expect("test agent has a model"),
    );

    let (mut rx, handle) = agent.run_stream(ran.clone(), "look it up", vec![]);
    let mut stopped = false;
    while let Some(event) = rx.recv().await {
        match event {
            RunEvent::TurnIncomplete(ending) if ending.reason == IncompleteReason::RepeatLoop => {
                stopped = true;
            }
            RunEvent::TurnIncomplete(ending) if ending.reason == IncompleteReason::IterationCap => {
                panic!("the refused streak must end it, not the iteration cap")
            }
            _ => {}
        }
    }
    let _ = handle.await;

    assert!(stopped);
    assert_eq!(
        ran.load(Ordering::SeqCst),
        2,
        "the call and its one free re-run"
    );
    assert_eq!(requests.lock().unwrap().len(), REREAD_REQUESTS);
}

/// A request over the soft input budget has its oldest tool results stubbed
/// before it is sent. The model that then asks for the first again gets it:
/// the stub invited it, and the ledger of that request no longer lists the
/// call whose result the model does not have.
#[tokio::test]
async fn a_call_shed_over_the_soft_budget_runs_again_and_leaves_the_ledger() {
    let (files, mut turns) = four_reads();
    turns.insert(4, call_turn("r1", "read", &read_args("note1.md")));
    // Measure the requests once with room to spare, then size the window so
    // the request after the fourth read is over the soft input budget by a
    // little, and the one before it is not.
    let (dir, ctx) = workspace_of(&files);
    let model = ScriptedModel::new(turns.clone()).with_context_window(1_000_000);
    let requests = model.requests.clone();
    runner(model, &dir)
        .run_with_events(ctx, "read the notes", &[], None)
        .await
        .expect("the run ends");
    let measured = estimates(&requests);
    let soft = measured[4] - 100;
    assert!(measured[3] < soft, "{measured:?}");
    let mut window = soft;
    while capabilities_core::budget::WindowPlan::new(window).soft_input < soft {
        window += 8;
    }
    let plan = capabilities_core::budget::WindowPlan::new(window);
    assert!(
        plan.proactive > measured[4],
        "the proactive shed of the carried history is not what acts: {plan:?} {measured:?}"
    );

    let (dir, ctx) = workspace_of(&files);
    let model = ScriptedModel::new(turns).with_context_window(window);
    let requests = model.requests.clone();
    // What the call returned is read off the event: the window is small, so a
    // later request stubs the result in the saved history too.
    let (mut rx, handle) = runner(model, &dir).run_stream(ctx, "read the notes", vec![]);
    let mut again = String::new();
    while let Some(event) = rx.recv().await {
        if let RunEvent::ToolEnd {
            call_id, result, ..
        } = event
        {
            if call_id == "r1" {
                again = result;
            }
        }
    }
    let _ = handle.await;

    let requests = requests.lock().unwrap().clone();
    assert!(!stubbed(&requests[3]), "before: {window} {measured:?}");
    assert!(stubbed(&requests[4]), "the oldest result was stubbed");
    sent_again_runs(&again);
    // The ledger's own lines (the request's other blocks name the files read).
    let ledger = |request: &CompletionRequest| -> Vec<String> {
        request
            .messages
            .iter()
            .flat_map(|message| {
                message
                    .text_content()
                    .lines()
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .filter(|line| line.starts_with("- read("))
            .collect()
    };
    let before = ledger(&requests[3]);
    assert_eq!(before.len(), 3, "{before:?}");
    assert!(before[0].contains("note1.md"), "{before:?}");
    let after = ledger(&requests[4]);
    assert_eq!(
        after.len(),
        3,
        "the call whose result was stubbed is not listed as done: {after:?}"
    );
    assert!(
        after.iter().all(|line| !line.contains("note1.md")),
        "{after:?}"
    );
}

// ── B: a read the retry guard waits for must decode ──────────────────────

/// After two failed edits of a file the retry guard waits for a `read` of it,
/// and lets it through the repeat guard. A `read` whose arguments do not
/// decode is no such read: sent every turn it is refused as a repeat and the
/// run ends, where it used to run to the iteration cap.
#[tokio::test]
async fn an_undecodable_read_the_retry_guard_waits_for_is_still_a_repeat() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let edit = |new: &str| {
        serde_json::json!({"path": "notes.md", "old_str": "gone", "new_str": new}).to_string()
    };
    let bad_read = r#"{"path":"notes.md","start_line":"x"}"#;
    let mut turns = vec![
        call_turn("r0", "read", &read_args("notes.md")),
        call_turn("e1", "edit", &edit("one")),
        call_turn("e2", "edit", &edit("two")),
    ];
    turns.extend((0..12).map(|i| call_turn(&format!("bad{i}"), "read", bad_read)));

    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();
    let agent = runner(model, &dir);
    let (mut rx, handle) = agent.run_stream(ctx, "fix it", vec![]);
    let mut events = Vec::new();
    while let Some(event) = rx.recv().await {
        events.push(event);
    }
    let _ = handle.await;
    // The read, two edits, the one decode error and the three refusals.
    assert_eq!(requests.lock().unwrap().len(), 3 + 1 + 3 + REPORT_REQUEST);

    assert!(
        ended_by_the_refused_streak(&events),
        "the repeat guard ends the loop, not the iteration cap"
    );
    let decode_errors = events
        .iter()
        .filter(|event| {
            matches!(event, RunEvent::ToolEnd { result, .. } if result.starts_with(r#"{"code":"error","error":"tool argument decode failed"#))
        })
        .count();
    assert_eq!(decode_errors, 1, "it decoded badly once, then was a repeat");
}

// ── The loop shapes: what ends a run, and after how many requests ────────

/// Run `agent` on `ctx` to its end, collecting the events.
async fn events_of(
    agent: Arc<Runner<CapabilityContext, String>>,
    ctx: CapabilityContext,
) -> Vec<RunEvent<String>> {
    let (mut rx, handle) = agent.run_stream(ctx, "go", vec![]);
    let mut events = Vec::new();
    while let Some(event) = rx.recv().await {
        events.push(event);
    }
    let _ = handle.await;
    events
}

/// The run ended by the refused-call streak, and not by the iteration cap: it
/// is incomplete, with the report written for the model that gave none.
fn ended_by_the_refused_streak(events: &[RunEvent<String>]) -> bool {
    events.iter().any(|event| {
        matches!(
            event,
            RunEvent::TurnIncomplete(ending) if ending.reason == IncompleteReason::RepeatLoop
        )
    }) && !events.iter().any(|event| {
        matches!(
            event,
            RunEvent::TurnIncomplete(ending) if ending.reason == IncompleteReason::IterationCap
        )
    })
}

/// Two reads alternated: each runs once and every one after is refused, so
/// the refused streak ends it: two requests that run, then three refused.
#[tokio::test]
async fn two_calls_alternated_end_by_the_refused_streak() {
    let (dir, ctx) = workspace(&[("a.md", "alpha\n"), ("b.md", "beta\n")]);
    let turns: Vec<_> = (0..20)
        .map(|i| {
            call_turn(
                &format!("r{i}"),
                "read",
                &read_args(if i % 2 == 0 { "a.md" } else { "b.md" }),
            )
        })
        .collect();
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let events = events_of(runner(model, &dir), ctx).await;

    assert!(ended_by_the_refused_streak(&events));
    assert_eq!(requests.lock().unwrap().len(), 2 + 3 + REPORT_REQUEST);
}

/// A write of what the file holds and a read of it alternated: the write does
/// not change the workspace, so nothing is forgiven, and it ends as the
/// two reads do. The write runs once (`UNCHANGED`); five requests: the read,
/// the write, then three refused.
#[tokio::test]
async fn an_identical_write_and_a_read_alternated_end_by_the_refused_streak() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let turns: Vec<_> = (0..20)
        .map(|i| {
            if i % 2 == 0 {
                call_turn(&format!("r{i}"), "read", &read_args("notes.md"))
            } else {
                call_turn(
                    &format!("w{i}"),
                    "write",
                    &write_args("notes.md", "alpha\n"),
                )
            }
        })
        .collect();
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let events = events_of(runner(model, &dir), ctx).await;

    assert!(ended_by_the_refused_streak(&events));
    assert_eq!(requests.lock().unwrap().len(), 2 + 3 + REPORT_REQUEST);
}

/// A search written to a scratch file and a read alternated: the redirect to
/// `/tmp` is not a change of the workspace, so the line is still the
/// inspection its programs make it and the repeat guard stands; it ends as the
/// plain loop does, after two requests that run and three refused.
#[tokio::test]
async fn a_redirect_to_a_scratch_file_and_a_read_alternated_end_by_the_refused_streak() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let scratch = format!("/tmp/lulu-guard-test-{}.txt", std::process::id());
    let search = bash_args(&format!("grep -rn alpha . > {scratch}"));
    let turns: Vec<_> = (0..20)
        .map(|i| {
            if i % 2 == 0 {
                call_turn(&format!("g{i}"), "bash", &search)
            } else {
                call_turn(&format!("r{i}"), "read", &read_args("notes.md"))
            }
        })
        .collect();
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let events = events_of(runner(model, &dir), ctx).await;
    let _ = std::fs::remove_file(&scratch);

    assert!(ended_by_the_refused_streak(&events));
    assert_eq!(requests.lock().unwrap().len(), 2 + 3 + REPORT_REQUEST);
}

/// A line the code cannot say only reads (`ls && rm x`) is `Unknown`: it may
/// in fact change files, and the guards still treat it as the read it starts
/// as, so that a model that repeats it is bounded. It is told no hint, and a
/// listing after it is a repeat of the listing before it.
#[tokio::test]
async fn an_unknown_line_that_removes_a_file_is_still_treated_as_a_read() {
    let (dir, ctx) = workspace(&[("x", "x\n")]);
    set_session_mode(&ctx, Mode::Bypass);
    let model = ScriptedModel::new(vec![
        call_turn("l1", "bash", &bash_args("ls")),
        call_turn("rm", "bash", &bash_args("ls && rm x")),
        call_turn("l2", "bash", &bash_args("ls")),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run(ctx, "list, remove, list", &[])
        .await
        .expect("the run ends");

    assert!(!dir.path().join("x").exists(), "it did remove the file");
    let second_listing = result_of(&result.new_messages, "l2");
    assert!(repeated(&second_listing), "{second_listing}");
    assert!(!result_of(&result.new_messages, "rm").contains("inspection_hint"));
}

/// The ordinary look-around lines the strict rule does not know to only read
/// (`xargs`, `awk`, `||`, a command substitution) are `Unknown`, so they are
/// gathering calls the repeat guard counts: a model that sends one every turn
/// ends by the refused-call streak after four requests (one that runs, three
/// refused), and does not run to the iteration cap.
#[tokio::test]
async fn an_unknown_look_around_line_repeated_every_turn_ends_by_the_refused_streak() {
    for line in [
        "find . -name '*.txt' | xargs grep -n marker",
        "cat a.txt | awk '{print $1}'",
        "cat missing.txt 2>/dev/null || echo missing",
        "wc -l $(find . -name '*.txt')",
        "ls $(pwd)",
    ] {
        let (dir, ctx) = workspace(&[("a.txt", "marker one\n")]);
        set_session_mode(&ctx, Mode::Bypass);
        let turns: Vec<_> = (0..20)
            .map(|i| call_turn(&format!("b{i}"), "bash", &bash_args(line)))
            .collect();
        let model = ScriptedModel::new(turns);
        let requests = model.requests.clone();

        let events = events_of(runner(model, &dir), ctx).await;

        assert!(ended_by_the_refused_streak(&events), "{line}");
        assert_eq!(
            requests.lock().unwrap().len(),
            1 + 3 + REPORT_REQUEST,
            "{line}"
        );
    }
}

/// The same line with a result too large for the window: shed, it is run once
/// more, and shed again it is refused, as for any call: five requests.
#[tokio::test]
async fn a_large_unknown_line_shed_and_rerun_ends_after_one_free_rerun() {
    let mut body = String::new();
    for i in 0..3_000 {
        let _ = writeln!(body, "marker line {i}");
    }
    let (dir, ctx) = workspace(&[("big.txt", body.as_str())]);
    set_session_mode(&ctx, Mode::Bypass);
    let line = "find . -name 'big.txt' | xargs cat";
    let turns: Vec<_> = (0..20)
        .map(|i| call_turn(&format!("b{i}"), "bash", &bash_args(line)))
        .collect();
    let cut: Vec<(u32, f64)> = (1..20).map(|call| (call, 0.3)).collect();
    let model = ScriptedModel::new(turns).reporting(&[&[(0, 1.0)], cut.as_slice()].concat());
    let requests = model.requests.clone();

    let events = events_of(runner(model, &dir), ctx).await;

    assert!(ended_by_the_refused_streak(&events));
    assert_eq!(requests.lock().unwrap().len(), REREAD_REQUESTS);
    let results: Vec<String> = events
        .iter()
        .filter_map(|event| match event {
            RunEvent::ToolEnd { result, .. } => Some(result.clone()),
            _ => None,
        })
        .collect();
    assert!(
        results[0].contains("marker line 0"),
        "{}",
        &results[0][..80]
    );
    assert!(results[1].contains("marker line 0"), "the free re-run");
    assert!(results[2..].iter().all(|body| repeated(body)));
}

/// A workspace that lives in a scratch folder is still the workspace: a
/// program written to its absolute path with a heredoc is a file written
/// there (`WritesFile`), not a scratch write. Rewritten, the same run line
/// executes again, as it does when the path is relative.
#[tokio::test]
async fn a_heredoc_to_an_absolute_path_in_a_workspace_under_the_temp_folder_is_a_write() {
    let (dir, ctx) = workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let target = dir.path().join("prog.sh");
    let first = format!(
        "cat > {} << 'EOF'\necho first\nexit 3\nEOF",
        target.display()
    );
    let second = format!("cat > {} << 'EOF'\necho second\nEOF", target.display());
    let run = format!("sh {}", target.display());
    let model = ScriptedModel::new(vec![
        call_turn("w1", "bash", &bash_args(&first)),
        call_turn("p1", "bash", &bash_args(&run)),
        call_turn("w2", "bash", &bash_args(&second)),
        call_turn("p2", "bash", &bash_args(&run)),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run(ctx, "write, run, fix, run", &[])
        .await
        .expect("the run ends");

    let second_run = result_of(&result.new_messages, "p2");
    assert!(second_run.contains("second"), "{second_run}");
    assert!(!repeated(&second_run));
}

/// Two spellings of one call, with the keys in another order, are one call:
/// one count, so the second is refused as a repeat.
#[tokio::test]
async fn the_order_of_an_arguments_keys_does_not_make_a_new_call() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha\nbeta\n")]);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", r#"{"path":"notes.md","start_line":1}"#),
        call_turn("r2", "read", r#"{"start_line":1,"path":"notes.md"}"#),
        text_turn("done"),
    ]);

    let result = runner(model, &dir)
        .run(ctx, "read it twice", &[])
        .await
        .expect("the run ends");

    assert!(result_of(&result.new_messages, "r1").contains("alpha"));
    assert!(repeated(&result_of(&result.new_messages, "r2")));
}

// ── D: a stall is nudged again after progress ────────────────────────────

fn stall_turn(n: usize) -> Vec<StreamEvent> {
    text_turn(&format!("Let me read the next note ({n}):"))
}

/// A workspace of `n` notes (`n0.md` …) and a model that plays `turns`.
fn stalling(n: usize, turns: Vec<Vec<StreamEvent>>) -> (tempfile::TempDir, ScriptedModel) {
    let files: Vec<(String, String)> = (0..n)
        .map(|i| (format!("n{i}.md"), format!("note-{i}\n")))
        .collect();
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(name, body)| (name.as_str(), body.as_str()))
        .collect();
    let (dir, _) = workspace(&refs);
    (dir, ScriptedModel::new(turns))
}

fn note_ctx(dir: &tempfile::TempDir) -> CapabilityContext {
    let mut ctx = CapabilityContext::detached();
    ctx.session_id = Arc::from("bad-model");
    ctx.workspace_dirs = Arc::from([dir.path().to_path_buf()]);
    ctx
}

/// Stall, nudge, two calls, stall again, nudge again, two calls: the turn goes
/// on and ends in an answer. The call the nudge's retry forces and one the
/// model made on its own are progress; the second stall is a new one.
#[tokio::test]
async fn a_stall_after_two_calls_is_nudged_again_and_the_turn_goes_on() {
    let (dir, model) = stalling(
        4,
        vec![
            stall_turn(1),
            call_turn("r0", "read", &read_args("n0.md")),
            call_turn("r1", "read", &read_args("n1.md")),
            stall_turn(2),
            call_turn("r2", "read", &read_args("n2.md")),
            call_turn("r3", "read", &read_args("n3.md")),
            text_turn("All notes read."),
        ],
    );
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run(note_ctx(&dir), "read the notes", &[])
        .await
        .expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("All notes read.".into()));
    let requests = requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 7);
    let choices: Vec<_> = requests.iter().map(|r| r.tool_choice).collect();
    assert_eq!(
        choices,
        [
            ToolChoice::Auto,
            ToolChoice::Required,
            ToolChoice::Auto,
            ToolChoice::Auto,
            ToolChoice::Required,
            ToolChoice::Auto,
            ToolChoice::Auto
        ],
        "each retry after a stall requires a call"
    );
    assert_eq!(stall_nudges(&requests[6]), 2);
    let nudge = "Your last reply made no tool call, so nothing ran. Make the tool call now.";
    assert!(requests[6].messages.iter().any(|m| m.role == Role::User
        && m.text_content().starts_with("<lulu_notice kind=\"")
        && m.text_content().contains(nudge)));
}

/// Stall, nudge, ONE call, stall: the turn ends incomplete. The one call is the
/// one the nudge's retry requires of the model, so it is no progress: a model
/// that only stalls would otherwise get every nudge there is. It ends after
/// three requests.
#[tokio::test]
async fn a_stall_after_only_the_call_the_nudge_forced_ends_the_turn_incomplete() {
    let (dir, model) = stalling(
        2,
        vec![
            stall_turn(1),
            call_turn("r0", "read", &read_args("n0.md")),
            stall_turn(2),
            text_turn("never requested"),
        ],
    );
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run(note_ctx(&dir), "read the notes", &[])
        .await
        .expect("the run ends");

    assert_eq!(
        result.end,
        RunEnd::Incomplete(TurnIncomplete {
            reason: IncompleteReason::Stalled,
            promised: "Let me read the next note (2):".into(),
            recovery_spent: false,
        })
    );
    let requests = requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 3, "the fourth turn was never requested");
    assert_eq!(stall_nudges(&requests[2]), 1);
}

/// A model that recovers and stalls again every time is nudged three times
/// and the fourth stall ends the turn, however many calls it made between.
/// Ten requests.
#[tokio::test]
async fn a_fourth_stall_ends_the_turn_whatever_ran_between() {
    let (dir, model) = stalling(
        6,
        vec![
            stall_turn(1),
            call_turn("r0", "read", &read_args("n0.md")),
            call_turn("r1", "read", &read_args("n1.md")),
            stall_turn(2),
            call_turn("r2", "read", &read_args("n2.md")),
            call_turn("r3", "read", &read_args("n3.md")),
            stall_turn(3),
            call_turn("r4", "read", &read_args("n4.md")),
            call_turn("r5", "read", &read_args("n5.md")),
            stall_turn(4),
            text_turn("never requested"),
        ],
    );
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run(note_ctx(&dir), "read the notes", &[])
        .await
        .expect("the run ends");

    assert!(
        matches!(
            &result.end,
            RunEnd::Incomplete(TurnIncomplete {
                reason: IncompleteReason::Stalled,
                ..
            })
        ),
        "{:?}",
        result.end
    );
    let requests = requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 10);
    assert_eq!(stall_nudges(&requests[9]), 3, "three nudges, not four");
}

/// A call that was refused is no progress: a model that stalls, is nudged,
/// repeats a call that was refused, and stalls again is not nudged again.
#[tokio::test]
async fn a_refused_call_is_no_progress_for_the_stall_guard() {
    let (dir, model) = stalling(
        1,
        vec![
            call_turn("r0", "read", &read_args("n0.md")),
            stall_turn(1),
            call_turn("r1", "read", &read_args("n0.md")),
            stall_turn(2),
            text_turn("never requested"),
        ],
    );

    let result = runner(model, &dir)
        .run(note_ctx(&dir), "read the notes", &[])
        .await
        .expect("the run ends");

    // The first nudge was free (no stall before it); the refused repeat
    // between the stalls ran nothing, so the second stall ends the turn.
    assert!(
        matches!(
            &result.end,
            RunEnd::Incomplete(TurnIncomplete {
                reason: IncompleteReason::Stalled,
                ..
            })
        ),
        "{:?}",
        result.end
    );
    let refusal = result_of(&result.new_messages, "r1");
    assert!(repeated(&refusal), "{refusal}");
}

/// An empty reply is nudged to make the tool call it needs or to answer, and
/// the retry does not require a call: the nudge offers the answer too.
#[tokio::test]
async fn an_empty_reply_is_nudged_to_call_or_answer_and_the_retry_may_answer() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(vec![
        vec![StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        }],
        text_turn("It says alpha-marker."),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run(ctx, "what is in notes.md?", &[])
        .await
        .expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("It says alpha-marker.".into()));
    let requests = requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].tool_choice, ToolChoice::Auto);
    let last = requests[1].messages.last().expect("a message");
    assert_eq!(
        last.text_content(),
        notice(
            crate::NudgeKind::EmptyReply,
            "Your last reply was empty. Make the tool call you need, or give your final answer now."
        )
    );
}

// ── E: lists of tools name what can be called now ────────────────────────

/// A call to a tool that does not exist is answered with the tools of the
/// request it answered: once reading has stopped they do not include the
/// ones the request no longer offers.
#[tokio::test]
async fn an_unknown_tool_lists_the_tools_the_request_advertised() {
    let (dir, ctx) = seen_workspace(&[]);
    set_session_mode(&ctx, Mode::Bypass);
    let stop = NO_PROGRESS_STOP as usize;
    let mut turns = stuck_turns("read", stop);
    turns.push(call_turn("u1", "frobnicate", "{}"));
    turns.push(text_turn("done"));
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run(ctx, "read everything", &[])
        .await
        .expect("the run ends");

    let requests = requests.lock().unwrap().clone();
    let listed = advertised(&requests[stop + 1]);
    assert!(!listed.split(", ").any(|name| name == "read"), "{listed}");
    assert!(listed.contains("bash"), "{listed}");
    assert_eq!(
        result_of(&result.new_messages, "u1"),
        serde_json::json!({
            "code": "error",
            "error": format!(
                "unknown tool: frobnicate. Call a tool by its exact name, or answer if you \
                 already have enough. The tools you can call now: {listed}."
            )
        })
        .to_string()
    );
}

/// A reply that is a tool call written as text, which cannot be recovered, is
/// sent back naming the tools the request offered.
#[tokio::test]
async fn a_tool_call_written_as_text_is_sent_back_with_the_advertised_tools() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(vec![
        text_turn("<tool_call>{\"name\":\"frobnicate\",\"arguments\":{}}</tool_call>"),
        text_turn("It says alpha-marker."),
    ]);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run(ctx, "what is in notes.md?", &[])
        .await
        .expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("It says alpha-marker.".into()));
    let requests = requests.lock().unwrap().clone();
    let listed = advertised(&requests[0]);
    assert_eq!(
        requests[1]
            .messages
            .last()
            .expect("a message")
            .text_content(),
        notice(
            crate::NudgeKind::MalformedCall,
            &format!(
                "Your last message looks like a tool call written as text, so nothing ran. \
                 Make it as a real tool call, with one of these tools: {listed}."
            )
        )
    );
    assert_eq!(requests[1].tool_choice, ToolChoice::Required);
}

// ── G: the work ledger's header ──────────────────────────────────────────

#[tokio::test]
async fn the_work_ledger_says_a_repeat_returns_the_same_result() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(vec![
        call_turn("r1", "read", &read_args("notes.md")),
        text_turn("done"),
    ]);
    let requests = model.requests.clone();

    runner(model, &dir)
        .run(ctx, "read notes.md", &[])
        .await
        .expect("the run ends");

    let requests = requests.lock().unwrap();
    let ledger = requests[1]
        .messages
        .iter()
        .map(Message::text_content)
        .find(|text| text.contains("Already done this run"))
        .expect("the ledger");
    assert!(
        ledger.contains(
            "Already done this run (a repeat returns the same result):\n\
             - read({\"path\":\"notes.md\"}) -> FILE notes.md (lines 1-1 of 1)"
        ),
        "{ledger}"
    );
    assert!(!ledger.contains("do NOT repeat"), "{ledger}");
}

/// A miss and an empty search are calls with nothing new, though only the
/// run can tell: a streak of them at the limit refuses a read of lines
/// already returned.
#[tokio::test]
async fn misses_and_empty_searches_count_toward_the_limit() {
    let (dir, ctx) = seen_workspace(&[]);
    let mut turns = vec![first_look("read")];
    turns.extend(
        (0..5).map(|i| call_turn(&format!("x{i}"), "read", &read_args(&format!("gone{i}.rs")))),
    );
    turns.extend((0..3).map(|i| {
        let args = serde_json::json!({ "pattern": format!("no-such-text-{i}") });
        call_turn(&format!("s{i}"), "text_search", &args.to_string())
    }));
    turns.push(reread("read", 0));
    turns.push(text_turn("done"));

    let result = runner(ScriptedModel::new(turns), &dir)
        .run(ctx, "find the thing", &[])
        .await
        .expect("the run ends");

    assert!(result_of(&result.new_messages, "x0").contains("not found"));
    let refused = result_of(&result.new_messages, "rr0");
    assert!(refused.contains(&no_progress_refusal(8)), "{refused}");
}

/// A new file ends the streak: the same eight calls with nothing new, a read
/// of a file not read before, and the reread runs.
#[tokio::test]
async fn a_new_file_ends_the_no_progress_streak() {
    let (dir, ctx) = seen_workspace(&[("other.md", "something new\n")]);
    let mut turns = vec![first_look("read")];
    turns.extend(
        (0..5).map(|i| call_turn(&format!("x{i}"), "read", &read_args(&format!("gone{i}.rs")))),
    );
    turns.extend((0..3).map(|i| {
        let args = serde_json::json!({ "pattern": format!("no-such-text-{i}") });
        call_turn(&format!("s{i}"), "text_search", &args.to_string())
    }));
    turns.push(call_turn("new", "read", &read_args("other.md")));
    turns.push(reread("read", 0));
    turns.push(text_turn("done"));

    let result = runner(ScriptedModel::new(turns), &dir)
        .run(ctx, "find the thing", &[])
        .await
        .expect("the run ends");

    assert!(result_of(&result.new_messages, "new").contains("something new"));
    let again = result_of(&result.new_messages, "rr0");
    assert!(again.contains("line-15"), "{again}");
}

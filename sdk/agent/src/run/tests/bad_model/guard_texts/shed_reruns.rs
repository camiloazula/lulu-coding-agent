//! Guard-text tests: a result shed from the request runs again, and a waited-for read decodes.

use super::*;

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
        .run_request(ctx, RunRequest::prompt("read note1"))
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
        .run_request(ctx, RunRequest::prompt("read note1"))
        .await
        .expect("the run ends");

    assert!(stubbed(&requests.lock().unwrap()[2]), "the cut shed it");
    sent_again_runs(&result_of(&result.new_messages, "r1"));
}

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
                Ok::<_, String>(format!(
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
        .run_request(ctx, RunRequest::prompt("read the notes"))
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

//! Bad-model tests of shedding tool output on the counted size, and of a silent cut.

use super::*;

/// A server out of memory is not an overflow: the run does not shed tool
/// results and send again (the machine, not the window, is full), it ends
/// with the server's error. An overflow at the same point does shed and
/// recover — the contrast pins which error takes which path.
#[tokio::test]
async fn a_server_out_of_memory_is_neither_shed_nor_sent_again() {
    fn out_of_memory() -> model::ModelError {
        model::ModelError::ServerOutOfMemory {
            status: 400,
            message: "oMLX prefill memory guard rejected this prompt".into(),
        }
    }
    fn overflow() -> model::ModelError {
        model::ModelError::ContextOverflow { window: None }
    }
    let script = || {
        vec![
            call_turn("r1", "read", &read_args("notes.md")),
            text_turn("unused: the failing call consumes this turn"),
            text_turn("It says alpha-marker."),
        ]
    };

    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(script()).erroring(1, out_of_memory);
    let requests = model.requests.clone();
    let Err(error) = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("what is in notes.md?"))
        .await
    else {
        panic!("the run fails");
    };
    assert!(
        matches!(
            error,
            RunError::Model(model::ModelError::ServerOutOfMemory { .. })
        ),
        "{error:?}"
    );
    assert_eq!(requests.lock().unwrap().len(), 2, "sent once, never again");

    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(script()).erroring(1, overflow);
    let requests = model.requests.clone();
    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("what is in notes.md?"))
        .await
        .expect("an overflow sheds and recovers");
    assert_eq!(result.end, RunEnd::Output("It says alpha-marker.".into()));
    assert_eq!(requests.lock().unwrap().len(), 3, "shed, then sent again");
}

/// After one response reports its size, the next request counts as the
/// reported size plus its growth, scaled the same way: the server's tokens,
/// not the estimate's.
#[tokio::test]
async fn a_reported_size_counts_the_next_request() {
    let (files, turns) = four_reads();
    let (dir, ctx) = workspace_of(&files);
    let model = ScriptedModel::new(turns).reporting(&[(0, 2.0)]);
    let requests = model.requests.clone();
    let (events_tx, mut events_rx) = mpsc::channel(256);
    runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("read the notes").events(events_tx))
        .await
        .expect("the run ends");

    let estimates = estimates(&requests);
    let mut counted = Vec::new();
    while let Ok(event) = events_rx.try_recv() {
        if let RunEvent::RequestCounted { tokens, .. } = event {
            counted.push(tokens);
        }
    }
    assert_eq!(counted.len(), estimates.len(), "one count per response");
    let reported = (estimates[0] as f64 * 2.0).ceil() as usize;
    assert_eq!(counted[0], reported, "the first is what the server said");
    let ratio = reported as f64 / estimates[0] as f64;
    let expected = (estimates[1] as f64 * ratio).ceil() as usize;
    assert_eq!(
        counted[1], expected,
        "the second: reported + growth, scaled"
    );
    let growth = (estimates[1] - estimates[0]) as f64 * ratio;
    assert!(
        (counted[1] as f64 - (reported as f64 + growth)).abs() <= 1.0,
        "{counted:?} {estimates:?}"
    );
}

/// The budget acts on the counted size: a server whose tokens run larger than
/// the estimate gets its oldest tool output shed where the bare estimate
/// would have sent everything.
#[tokio::test]
async fn the_shed_fires_on_the_counted_size_not_the_estimate() {
    let (files, turns) = four_reads();

    // Measure the requests once, with room to spare.
    let (dir, ctx) = workspace_of(&files);
    let model = ScriptedModel::new(turns.clone()).with_context_window(1_000_000);
    let requests = model.requests.clone();
    runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("read the notes"))
        .await
        .expect("the run ends");
    let measured = estimates(&requests);
    let (fourth, fifth) = (measured[3], measured[4]);

    // A window whose post-request soft limit sits between the fourth and the
    // fifth request once counted, and above the fifth by the estimate.
    let middle = (fourth + fifth) as f64 / 2.0;
    let factor = 1.2 * fifth as f64 / middle;
    let soft = (factor * middle).ceil() as usize;
    let mut window = soft;
    while capabilities_core::budget::WindowPlan::new(window).soft_input < soft {
        window += 1 + soft / 100;
    }
    let all_calls: Vec<(u32, f64)> = (0..5).map(|call| (call, factor)).collect();

    let (dir, ctx) = workspace_of(&files);
    let model = ScriptedModel::new(turns.clone())
        .with_context_window(window)
        .reporting(&all_calls);
    let counted = model.requests.clone();
    let (events, mut said) = mpsc::channel(1024);
    runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("read the notes").events(events))
        .await
        .expect("the run ends");
    let counted = counted.lock().unwrap().clone();
    assert!(!stubbed(&counted[3]), "the fourth fits once counted");
    assert!(
        stubbed(&counted[4]),
        "the fifth is over once counted: window {window}, factor {factor:.2}, {measured:?}"
    );
    // The shed is said, for the fifth request, with what it freed: observed,
    // not altered.
    let mut shed = Vec::new();
    while let Ok(event) = said.try_recv() {
        if let RunEvent::Shed {
            n, results, tokens, ..
        } = event
        {
            shed.push((n, results, tokens));
        }
    }
    assert_eq!(shed.len(), 1, "{shed:?}");
    assert_eq!(shed[0].0, 5);
    assert!(shed[0].1 > 0 && shed[0].2 > 0, "{shed:?}");

    let (dir, ctx) = workspace_of(&files);
    let model = ScriptedModel::new(turns).with_context_window(window);
    let bare = model.requests.clone();
    runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("read the notes"))
        .await
        .expect("the run ends");
    assert!(
        !stubbed(&bare.lock().unwrap()[4]),
        "by the estimate alone the fifth fits"
    );
    // The window did not change what was sent (no tool output spilled at
    // the smaller window), so the measurement holds for it.
    assert_eq!(estimates(&bare), measured);
}

/// A server that reads far less than was sent cut the conversation: the run
/// names it once and sheds every stale tool result, so the next request is
/// one the server will read whole.
#[tokio::test]
async fn a_silent_cut_is_named_once_and_old_tool_output_shed() {
    let (files, turns) = four_reads();
    let (dir, ctx) = workspace_of(&files);
    let model = ScriptedModel::new(turns).reporting(&[(0, 1.0), (1, 0.3), (2, 0.3)]);
    let requests = model.requests.clone();
    let (events_tx, mut events_rx) = mpsc::channel(256);
    runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("read the notes").events(events_tx))
        .await
        .expect("the run ends");

    let mut cuts = Vec::new();
    while let Ok(event) = events_rx.try_recv() {
        if let RunEvent::PromptCut { expected, reported } = event {
            cuts.push((expected, reported));
        }
    }
    assert_eq!(cuts.len(), 1, "named once: {cuts:?}");
    let (expected, reported) = cuts[0];
    assert!(reported < expected, "{cuts:?}");
    let requests = requests.lock().unwrap();
    assert!(!stubbed(&requests[1]), "before the cut nothing is shed");
    assert!(stubbed(&requests[2]), "after it the old tool output is");
}

/// There is no limit on how much a review reads, so what ends it is the
/// window: when shedding starts to drop what the model read this turn it is
/// told once to answer with what it has, and not when nothing was dropped.
#[tokio::test]
async fn the_model_is_told_once_when_shedding_drops_this_turns_reads() {
    let said = |events: &mut mpsc::Receiver<RunEvent<String>>| {
        let mut said = Vec::new();
        while let Ok(event) = events.try_recv() {
            if let RunEvent::Nudged {
                kind: crate::NudgeKind::ReadsShed,
                text,
                ..
            } = event
            {
                said.push(text.unwrap_or_default());
            }
        }
        said
    };
    let told = |request: &CompletionRequest| {
        request
            .messages
            .iter()
            .filter(|message| {
                message.role == Role::User
                    && message
                        .text_content()
                        .contains(guards::call_guards::READS_SHED_NOTICE)
            })
            .count()
    };

    // Nothing is dropped: nothing is said.
    let (files, turns) = four_reads();
    let (dir, ctx) = workspace_of(&files);
    let (events_tx, mut events) = mpsc::channel(256);
    runner(ScriptedModel::new(turns.clone()), &dir)
        .run_request(ctx, RunRequest::prompt("read the notes").events(events_tx))
        .await
        .expect("the run ends");
    assert_eq!(said(&mut events), Vec::<String>::new());

    // The server reads less than was sent, and the old results are shed.
    let (dir, ctx) = workspace_of(&files);
    let model = ScriptedModel::new(turns).reporting(&[(0, 1.0), (1, 0.3), (2, 0.3)]);
    let requests = model.requests.clone();
    let (events_tx, mut events) = mpsc::channel(256);
    runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("read the notes").events(events_tx))
        .await
        .expect("the run ends");
    assert_eq!(
        said(&mut events),
        [guards::call_guards::READS_SHED_NOTICE.to_string()]
    );
    let requests = requests.lock().unwrap();
    assert!(stubbed(&requests[2]), "the results were shed");
    assert_eq!(told(&requests[1]), 0, "nothing was shed before the cut");
    assert_eq!(told(&requests[2]), 1, "said with the results of the batch");
    assert_eq!(told(requests.last().expect("a request")), 1, "once");
    // It reaches the model as lulu's own note, under the one label.
    let note = requests[2]
        .messages
        .iter()
        .map(Message::text_content)
        .find(|text| text.contains(guards::call_guards::READS_SHED_NOTICE))
        .expect("the note");
    assert!(
        note.starts_with(&capabilities_core::lulu_notice(
            "reads_shed",
            guards::call_guards::READS_SHED_NOTICE
        )),
        "{note}"
    );
}

/// What the model no longer has the turn has not seen: after its reads are
/// shed from the request, the reads the stubs invite run, where the same
/// reads were refused when it still had them.
#[tokio::test]
async fn reads_shed_from_the_request_are_run_again_past_the_limit() {
    let limit = NO_PROGRESS_LIMIT as usize;
    // The first look and `limit` rereads leave the streak at the limit, and
    // one more reread follows.
    let script = || {
        let mut turns = stuck_turns("read", limit + 1);
        turns.push(text_turn("Here is what I found."));
        turns
    };
    let last_read = |results: &[String]| results[limit + 1].clone();

    // The model has them all the while: the last reread is refused.
    let (dir, ctx) = seen_workspace(&[]);
    let result = runner(ScriptedModel::new(script()), &dir)
        .run_request(ctx, RunRequest::prompt("summarise the file"))
        .await
        .expect("the run ends");
    let kept = last_read(&tool_results(&result.new_messages));
    assert!(kept.contains(&no_progress_refusal(limit)), "{kept}");

    // The server reads less than was sent just before it, and the results
    // are shed: the last reread runs.
    let (dir, ctx) = seen_workspace(&[]);
    let model = ScriptedModel::new(script()).reporting(&[
        (0, 1.0),
        (NO_PROGRESS_LIMIT, 0.3),
        (NO_PROGRESS_LIMIT + 1, 0.3),
    ]);
    let requests = model.requests.clone();
    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("summarise the file"))
        .await
        .expect("the run ends");
    assert!(
        stubbed(&requests.lock().unwrap()[limit + 1]),
        "the results were shed"
    );
    let shed = last_read(&tool_results(&result.new_messages));
    assert!(shed.contains("line-"), "it ran: {shed}");
    assert!(!shed.contains("you already have this"), "{shed}");
}

//! Bad-model tests of a broken tool-call stream: sent again once, or kept as a quote in the answer.

use super::*;

/// A stream that breaks during a tool call is sent again once, unchanged: the
/// broken reply is never recorded, the text streamed before the call is
/// marked a draft, and the call made on the retry runs.
#[tokio::test]
async fn a_tool_call_whose_stream_breaks_is_sent_again_once() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(vec![
        broken_call_turn("Let me read notes.md.", "r1", "read"),
        call_turn("r2", "read", &read_args("notes.md")),
        text_turn("It says alpha-marker."),
    ])
    .truncating(&[0]);
    let requests = model.requests.clone();
    let (events_tx, mut events_rx) = mpsc::channel(64);

    let (result, events) = reading_events(
        runner(model, &dir).run_request(
            ctx,
            RunRequest::prompt("what is in notes.md?").events(events_tx),
        ),
        &mut events_rx,
    )
    .await;
    let result = result.expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("It says alpha-marker.".into()));
    let results = tool_results(&result.new_messages);
    assert_eq!(results.len(), 1, "only the whole call ran");
    assert!(results[0].contains("alpha-marker"), "{results:?}");
    let requests = requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 3);
    assert_eq!(
        serde_json::to_value(&requests[1].messages).unwrap(),
        serde_json::to_value(&requests[0].messages).unwrap(),
        "the same request is sent again"
    );
    assert_eq!(requests[1].tool_choice, requests[0].tool_choice);

    let mut drafts = Vec::new();
    let mut sizes = Vec::new();
    for event in events {
        if let RunEvent::FinishRejected {
            capability,
            draft_bytes,
            ..
        } = event
        {
            drafts.push(capability);
            sizes.push(draft_bytes);
        }
    }
    assert_eq!(drafts, [RUN_LOOP_NAME], "the streamed text was a draft");
    assert_eq!(
        sizes,
        [Some("Let me read notes.md.".len())],
        "the draft is the stream's own text"
    );
}

/// A reply cut at the length limit and continued keeps its first part when the
/// continuation's stream breaks during a call and is sent again: the
/// draft is the broken stream's own text, not the reply before it.
#[tokio::test]
async fn a_broken_stream_after_a_continuation_rejects_only_its_own_text() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(vec![
        stop_turn("Let me ", StopReason::MaxTokens),
        broken_call_turn("read notes.md.", "r1", "read"),
        call_turn("r2", "read", &read_args("notes.md")),
        text_turn("It says alpha-marker."),
    ])
    .truncating(&[1]);
    let (events_tx, mut events_rx) = mpsc::channel(64);

    let (result, events) = reading_events(
        runner(model, &dir).run_request(
            ctx,
            RunRequest::prompt("what is in notes.md?").events(events_tx),
        ),
        &mut events_rx,
    )
    .await;
    let result = result.expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("It says alpha-marker.".into()));
    let mut streamed = String::new();
    let mut sizes = Vec::new();
    for event in events {
        match event {
            RunEvent::TextDelta(text) if sizes.is_empty() => streamed.push_str(&text),
            RunEvent::FinishRejected { draft_bytes, .. } => sizes.push(draft_bytes),
            _ => {}
        }
    }
    assert_eq!(streamed, "Let me read notes.md.");
    assert_eq!(sizes, [Some("read notes.md.".len())]);
    let kept = streamed.len() - sizes[0].unwrap();
    assert_eq!(&streamed[..kept], "Let me ", "the first part stands");
}

/// A stream that breaks again after its re-send ends the turn incomplete, not
/// in an error: the history keeps what the model wrote without the broken
/// call, and the journal names the tool.
#[tokio::test]
async fn a_tool_call_whose_stream_breaks_twice_ends_incomplete() {
    let (workspace_dir, ctx, layout) = journaled_workspace("20260926-truncated");
    let model = ScriptedModel::new(vec![
        broken_call_turn("Let me read notes.md.", "r1", "read"),
        broken_call_turn("Let me read notes.md.", "r2", "read"),
        text_turn("never requested"),
    ])
    .truncating(&[0, 1]);
    let requests = model.requests.clone();

    let result = runner(model, &workspace_dir)
        .run_request(ctx, RunRequest::prompt("what is in notes.md?"))
        .await
        .expect("a broken stream ends incomplete, not in an error");

    assert_eq!(
        result.end,
        RunEnd::Incomplete(TurnIncomplete {
            reason: IncompleteReason::Truncated,
            promised: "read".into(),
            recovery_spent: false,
        })
    );
    assert_eq!(requests.lock().unwrap().len(), 2, "re-sent once, no more");
    let last = result.new_messages.last().expect("the reply is kept");
    assert_eq!(last.role, Role::Assistant);
    assert_eq!(last.text_content(), "Let me read notes.md.");
    assert!(
        !last
            .parts
            .iter()
            .any(|part| matches!(part, Part::ToolCall { .. })),
        "the broken call is not recorded: {last:?}"
    );
    assert_eq!(
        journaled(
            &workspace_dir,
            &layout,
            history::HistoryKind::TurnIncomplete
        ),
        ["truncated: read"]
    );
}

/// What a quoted call leaves of an answer: the text before the call and
/// the text after it, around a call the server delivered whole.
fn quoted_in_the_answer(name: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::ThinkingDelta("The user wants the syntax.".into()),
        StreamEvent::TextDelta("A call is written as `".into()),
        StreamEvent::ToolCallStart {
            id: "q1".into(),
            name: name.into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "q1".into(),
            fragment: r#"{"KEY": "VALUE"}"#.into(),
        },
        StreamEvent::TextDelta("` and nothing else.".into()),
    ]
}

/// A call quoted in an answer, which the server took for a call to a tool
/// that does not exist, is not a broken call (session-errors plan, fix 2): a
/// call is real only when it names a tool the request offered. The text is
/// the answer, the call put back where it arrived as the server parsed it, and
/// nothing is sent again.
#[tokio::test]
async fn a_quoted_call_to_an_unknown_tool_is_part_of_the_answer() {
    let (dir, ctx, layout) = journaled_workspace("20261205-quoted");
    let model = ScriptedModel::new(vec![
        quoted_in_the_answer("NAME"),
        text_turn("never requested"),
    ])
    .truncating(&[0])
    .truncating_with(BROKEN_CALL.0, BROKEN_CALL.1);
    let requests = model.requests.clone();
    let (events_tx, mut events_rx) = mpsc::channel(256);

    let result = runner(model, &dir)
        .run_request(
            ctx,
            RunRequest::prompt("how is a call written?").events(events_tx),
        )
        .await
        .expect("the turn finishes");

    let whole =
        "A call is written as `<function=NAME><parameter=KEY>VALUE</parameter></function>` \
                 and nothing else.";
    assert_eq!(result.end, RunEnd::Output(whole.into()));
    assert_eq!(requests.lock().unwrap().len(), 1, "nothing is sent again");
    let saved = result.new_messages.last().expect("the answer is saved");
    assert_eq!(saved.role, Role::Assistant);
    assert_eq!(saved.text_content(), whole);
    assert!(
        !saved
            .parts
            .iter()
            .any(|part| matches!(part, Part::ToolCall { .. })),
        "no call is recorded: {saved:?}"
    );
    assert_eq!(
        journaled(&dir, &layout, history::HistoryKind::TurnCompleted),
        ["turn completed"]
    );
    assert!(journaled(&dir, &layout, history::HistoryKind::TurnIncomplete).is_empty());

    let mut streamed = String::new();
    let mut ends = Vec::new();
    while let Ok(event) = events_rx.try_recv() {
        match event {
            RunEvent::TextDelta(text) => streamed.push_str(&text),
            RunEvent::RequestEnd { ending, broke, .. } => ends.push((ending, broke)),
            RunEvent::FinishRejected { .. } | RunEvent::Nudged { .. } => {
                panic!("the answer is neither a draft nor nudged: {event:?}")
            }
            _ => {}
        }
    }
    assert_eq!(streamed, "A call is written as `` and nothing else.");
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0].0, RequestEnding::Answered);
    let broke = ends[0].1.as_ref().expect("the evidence stays");
    assert_eq!(broke.code.as_deref(), Some(BROKEN_CALL.0));
    assert_eq!(broke.calls.len(), 1);
    assert_eq!(broke.calls[0].name, "NAME");
    assert_eq!(broke.calls[0].args, r#"{"KEY": "VALUE"}"#);
}

/// The server's word that a call did not parse, with no call delivered before
/// it, may be a real call whose text it kept back (a preamble and nothing
/// else arrives): the request is sent again once before the text is taken for
/// the answer.
#[tokio::test]
async fn a_broken_call_error_with_no_call_delivered_is_sent_again_first() {
    let model = ScriptedModel::new(vec![
        vec![StreamEvent::TextDelta("Checking the notes.".into())],
        text_turn("notes.md says alpha-marker."),
    ])
    .truncating(&[0])
    .truncating_with(BROKEN_CALL.0, BROKEN_CALL.1);
    let requests = model.requests.clone();
    let (dir, ctx) = workspace(&[]);

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("what is in notes.md?"))
        .await
        .expect("the turn finishes");

    assert_eq!(
        result.end,
        RunEnd::Output("notes.md says alpha-marker.".into())
    );
    assert_eq!(requests.lock().unwrap().len(), 2, "sent again once");
}

/// The resend that breaks the same way (the session's second attempt: the
/// error, the text, no call) is the answer: the text as streamed is kept.
#[tokio::test]
async fn a_broken_call_error_that_comes_again_with_no_call_keeps_the_text_as_the_answer() {
    let turn = || {
        vec![
            StreamEvent::TextDelta("A call is written with tags. ".into()),
            StreamEvent::TextDelta("That is the whole answer.".into()),
        ]
    };
    let model = ScriptedModel::new(vec![turn(), turn(), text_turn("never requested")])
        .truncating(&[0, 1])
        .truncating_with(BROKEN_CALL.0, BROKEN_CALL.1);
    let requests = model.requests.clone();
    let (dir, ctx, layout) = journaled_workspace("20261205-no-call");

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("how is a call written?"))
        .await
        .expect("the turn finishes");

    let answer = "A call is written with tags. That is the whole answer.";
    assert_eq!(result.end, RunEnd::Output(answer.into()));
    assert_eq!(
        requests.lock().unwrap().len(),
        2,
        "sent again once, no more"
    );
    assert_eq!(result.new_messages.last().unwrap().text_content(), answer);
    assert_eq!(
        journaled(&dir, &layout, history::HistoryKind::TurnCompleted),
        ["turn completed"]
    );
}

/// A stream that just ended with a call open (no word from the server) is a
/// call that was cut off, whatever its name: it is never taken for a quote.
/// Sent again once, though the name is none the run has.
#[tokio::test]
async fn a_stream_that_ended_with_a_call_open_is_never_taken_for_a_quote() {
    let model = ScriptedModel::new(vec![
        quoted_call_turn("A call is written as `"),
        text_turn("never requested"),
    ])
    .truncating(&[0]);
    let requests = model.requests.clone();
    let (dir, ctx) = workspace(&[]);

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("how is a call written?"))
        .await
        .expect("the turn finishes");

    assert_eq!(requests.lock().unwrap().len(), 2, "sent again once");
    assert_eq!(result.end, RunEnd::Output("never requested".into()));
}

/// A reply that is nothing but a call to an unknown tool has no answer in it
/// to keep: it is sent again once, as a broken call always was, and ends
/// incomplete when it breaks again.
#[tokio::test]
async fn a_broken_call_with_no_text_is_still_sent_again() {
    let call_only = || {
        vec![
            StreamEvent::ToolCallStart {
                id: "q1".into(),
                name: "NAME".into(),
            },
            StreamEvent::ToolCallArgsDelta {
                id: "q1".into(),
                fragment: r#"{"KEY": "VALUE"}"#.into(),
            },
        ]
    };
    let model = ScriptedModel::new(vec![call_only(), call_only(), text_turn("never requested")])
        .truncating(&[0, 1])
        .truncating_with(BROKEN_CALL.0, BROKEN_CALL.1);
    let requests = model.requests.clone();
    let (dir, ctx) = workspace(&[]);

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("how is a call written?"))
        .await
        .expect("a broken call ends incomplete, not in an error");

    assert!(
        matches!(result.end, RunEnd::Incomplete(_)),
        "{:?}",
        result.end
    );
    assert_eq!(requests.lock().unwrap().len(), 2, "sent again once");
}

/// A broken call to a tool the request offered may be a real call: it is
/// sent again once, and the call made on the retry runs.
#[tokio::test]
async fn a_broken_call_to_an_offered_tool_is_sent_again_once() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(vec![
        broken_call_turn("Let me read notes.md.", "r1", "read"),
        call_turn("r2", "read", &read_args("notes.md")),
        text_turn("It says alpha-marker."),
    ])
    .truncating(&[0])
    .truncating_with(BROKEN_CALL.0, BROKEN_CALL.1);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("what is in notes.md?"))
        .await
        .expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("It says alpha-marker.".into()));
    let requests = requests.lock().unwrap().clone();
    assert_eq!(requests.len(), 3, "the request went twice");
    assert_eq!(
        serde_json::to_value(&requests[1].messages).unwrap(),
        serde_json::to_value(&requests[0].messages).unwrap(),
        "the same request, nothing added"
    );
    assert_eq!(tool_results(&result.new_messages).len(), 1);
}

/// A call is real when it names a tool the run has, whether or not this
/// request advertised it: once reading has stopped `read` is no longer
/// offered, but a call to it is what dispatch would take (and refuse), so a
/// broken one is sent again, not kept as an answer.
#[tokio::test]
async fn a_broken_call_to_a_tool_the_request_stopped_offering_is_sent_again() {
    let (dir, ctx) = seen_workspace(&[]);
    let stop = NO_PROGRESS_STOP as usize;
    let mut turns = stuck_turns("read", stop);
    turns.push(broken_call_turn("Reading one more.", "q1", "read"));
    turns.push(text_turn("Here is what I found."));
    let model = ScriptedModel::new(turns)
        .truncating(&[stop as u32 + 1])
        .truncating_with(BROKEN_CALL.0, BROKEN_CALL.1);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("summarise the file"))
        .await
        .expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("Here is what I found.".into()));
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), stop + 3, "the broken one went twice");
    assert!(
        !requests[stop + 1]
            .tools
            .iter()
            .any(|tool| tool.name == "read"),
        "read was no longer offered"
    );
}

/// A tool that is registered but not loaded yet (deferred, hidden by tool
/// search) is a tool a direct call still runs, so a broken call to it is a
/// real call: sent again, never kept as the answer.
#[tokio::test]
async fn a_broken_call_to_a_tool_not_loaded_yet_is_sent_again() {
    let hidden = Tool::from_def(
        ToolDef::new(
            "web_fetch",
            "Fetch a URL and return its content",
            serde_json::json!({"type":"object","properties":{}}),
        )
        .deferred(),
        |_ctx: CapabilityContext, _args: serde_json::Value| async {
            Ok::<String, String>(r#"{"code":"ok"}"#.to_string())
        },
    )
    .read_only();
    let model = ScriptedModel::new(vec![
        broken_call_turn("Fetching the page now.", "f1", "web_fetch"),
        text_turn("The page says alpha."),
    ])
    .truncating(&[0])
    .truncating_with(BROKEN_CALL.0, BROKEN_CALL.1);
    let requests = model.requests.clone();
    let search = capability_tool_search::register();
    let mut builder = Runner::<CapabilityContext, String>::builder()
        .model_arc(Arc::new(model))
        .system_prompt("sys")
        .tool(hidden);
    for tool in search.tools() {
        builder = builder.tool(tool);
    }
    let agent = Arc::new(
        builder
            .capabilities(vec![search])
            .build()
            .expect("test agent has a model"),
    );

    let result = agent
        .run_request(
            CapabilityContext::detached(),
            RunRequest::prompt("fetch the page"),
        )
        .await
        .expect("the run ends");

    assert_eq!(result.end, RunEnd::Output("The page says alpha.".into()));
    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 2, "sent again once");
    assert!(
        !requests[0]
            .tools
            .iter()
            .any(|offered| offered.name == "web_fetch"),
        "the tool was not advertised"
    );
}

/// The tags the run puts back are a quote, whatever else the text holds: a
/// parseable call to a tool the run has, written in the text beside it, is not
/// recovered into a call, and the text is not sent back as a malformed call.
#[tokio::test]
async fn a_quote_with_a_call_put_back_is_not_recovered_or_nudged() {
    let (dir, ctx) = workspace(&[("notes.md", "alpha-marker\n")]);
    let model = ScriptedModel::new(vec![
        vec![
            StreamEvent::TextDelta(
                "Two forms: `<function=read><parameter=path>notes.md</parameter></function>` and `"
                    .into(),
            ),
            StreamEvent::ToolCallStart {
                id: "q1".into(),
                name: "NAME".into(),
            },
            StreamEvent::ToolCallArgsDelta {
                id: "q1".into(),
                fragment: r#"{"KEY": "VALUE"}"#.into(),
            },
            StreamEvent::TextDelta("`.".into()),
        ],
        text_turn("never requested"),
    ])
    .truncating(&[0])
    .truncating_with(BROKEN_CALL.0, BROKEN_CALL.1);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("how is a call written?"))
        .await
        .expect("the run ends");

    assert_eq!(
        result.end,
        RunEnd::Output(
            "Two forms: `<function=read><parameter=path>notes.md</parameter></function>` and \
             `<function=NAME><parameter=KEY>VALUE</parameter></function>`."
                .into()
        )
    );
    assert!(tool_results(&result.new_messages).is_empty(), "nothing ran");
    assert_eq!(requests.lock().unwrap().len(), 1);
}

/// A broken call to an offered tool that breaks again ends the turn
/// incomplete, keeping the text and not the call, as ever.
#[tokio::test]
async fn a_broken_call_to_an_offered_tool_that_breaks_again_ends_incomplete() {
    let (dir, ctx, layout) = journaled_workspace("20261205-broken-twice");
    let model = ScriptedModel::new(vec![
        broken_call_turn("Let me read notes.md.", "r1", "read"),
        broken_call_turn("Let me read notes.md.", "r2", "read"),
        text_turn("never requested"),
    ])
    .truncating(&[0, 1])
    .truncating_with(BROKEN_CALL.0, BROKEN_CALL.1);
    let requests = model.requests.clone();

    let result = runner(model, &dir)
        .run_request(ctx, RunRequest::prompt("what is in notes.md?"))
        .await
        .expect("a broken call ends incomplete, not in an error");

    assert_eq!(
        result.end,
        RunEnd::Incomplete(TurnIncomplete {
            reason: IncompleteReason::Truncated,
            promised: "read".into(),
            recovery_spent: false,
        })
    );
    assert_eq!(
        requests.lock().unwrap().len(),
        2,
        "sent again once, no more"
    );
    let last = result.new_messages.last().expect("the reply is kept");
    assert_eq!(last.text_content(), "Let me read notes.md.");
    assert_eq!(
        journaled(&dir, &layout, history::HistoryKind::TurnIncomplete),
        ["truncated: read"]
    );
}

/// A salvaged answer still leaves the evidence in the trace, and reads as
/// answered: the request is answered and the turn is done, with the server's
/// code and the call it delivered among the request's facts (session-errors
/// plan, fixes 1 and 2).
#[tokio::test]
async fn a_salvaged_answer_leaves_the_server_error_in_the_trace_and_reads_as_answered() {
    let model = ScriptedModel::new(vec![quoted_in_the_answer("NAME")])
        .truncating(&[0])
        .truncating_with(BROKEN_CALL.0, BROKEN_CALL.1);

    let (end, ends, live) = run_and_fold(model).await;

    assert!(matches!(end, RunEnd::Output(_)), "{end:?}");
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0].0, RequestEnding::Answered);
    let trace = live.trace();
    let facts = request_facts_of(&trace, 0);
    assert_eq!(fact_of(&facts, "Status"), "Answered");
    assert_eq!(fact_of(&facts, "Error code"), BROKEN_CALL.0);
    assert_eq!(fact_of(&facts, "Error"), BROKEN_CALL.1);
    assert_eq!(
        fact_of(&facts, "Calls delivered"),
        r#"NAME {"KEY": "VALUE"} · 16 bytes"#
    );
    let turn_facts = TurnFacts {
        turn: &trace.turns[0],
        offset: chrono::FixedOffset::east_opt(0).expect("UTC"),
    }
    .of_turn();
    assert_eq!(fact_of(&turn_facts, "Status"), "Done");
}

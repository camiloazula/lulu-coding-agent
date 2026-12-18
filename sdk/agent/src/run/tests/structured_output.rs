use super::*;

/// A small typed structured output. `O != String`, so the run-loop takes
/// the `_return_output` path and the repair ladder applies.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema, PartialEq)]
struct TestOutput {
    answer: String,
}

/// A structured output with an array field, to exercise the finish-call
/// coercion (a weak model stringifies the array).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize, schemars::JsonSchema, PartialEq)]
struct ListOutput {
    items: Vec<String>,
}

fn user_tool_result(call_id: &str, content: &str) -> Message {
    Message::new(
        Role::User,
        vec![Part::ToolResult {
            call_id: call_id.into(),
            content: content.into(),
        }],
    )
}

#[test]
fn turn_history_shed_can_only_mutate_tail() {
    let prefix = vec![user_tool_result("prefix", "PREFIX-UNCHANGED")];
    let mut history = RunHistory::new(prefix.clone(), "test-run", None);
    history.push(user_tool_result("tail-1", &"x".repeat(5000)));
    history.push(user_tool_result("tail-2", &"y".repeat(5000)));

    let shed =
        history.shed_tail_tool_results(1, &mut |_| capabilities_core::budget::ShedKind::First);
    assert_eq!(
        shed.iter()
            .map(|shed| shed.call_id.as_str())
            .collect::<Vec<_>>(),
        ["tail-1"]
    );
    // The messages the turn pushed carry its run: a result shed is of it.
    assert_eq!(shed[0].run_id.as_deref(), Some("test-run"));
    let messages = history.to_vec();
    assert_messages_byte_identical(&messages[..prefix.len()], prefix.as_slice());
    assert!(
        matches!(&messages[1].parts[0], Part::ToolResult { content, .. } if content.as_ref() == capabilities_core::budget::SHED_STUB)
    );
    assert!(
        matches!(&messages[2].parts[0], Part::ToolResult { content, .. } if content.as_ref() != capabilities_core::budget::SHED_STUB)
    );
}

#[tokio::test]
async fn budget_shed_during_run_preserves_caller_prefix() {
    fn many_tool_calls_turn() -> Vec<StreamEvent> {
        let mut events = Vec::new();
        for n in 0..8 {
            let id = format!("call-{n}");
            events.push(StreamEvent::ToolCallStart {
                id: id.clone(),
                name: "make_context".into(),
            });
            events.push(StreamEvent::ToolCallArgsDelta {
                id: id.clone(),
                fragment: format!(r#"{{"n":{n}}}"#),
            });
            events.push(StreamEvent::ToolCallEnd { id });
        }
        events.push(StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::ToolUse),
        });
        events
    }

    let model = ScriptedModel::new(vec![
        many_tool_calls_turn(),
        vec![
            StreamEvent::TextDelta("done".into()),
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::EndTurn),
            },
        ],
    ])
    .with_context_window(2_000);

    let tool = Tool::from_def(
        ToolDef::new(
            "make_context",
            "return context",
            serde_json::json!({"type": "object"}),
        ),
        |(), args| {
            Box::pin(async move {
                let n = args
                    .get("n")
                    .and_then(serde_json::Value::as_u64)
                    .unwrap_or(0);
                Ok::<_, String>(format!("tail-result-{n}-{}", "x".repeat(880)))
            })
        },
    )
    .read_only();

    let agent = Arc::new(
        Runner::<(), String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(tool)
            .max_iterations(5)
            .build()
            .expect("test agent has a model"),
    );

    let prefix = vec![
        Message::user("previous user"),
        user_tool_result("prefix-tool", "PREFIX-TOOL-RESULT-MUST-STAY-BYTE-IDENTICAL"),
    ];
    let result = agent
        .run_request((), RunRequest::prompt("go").history(&prefix))
        .await
        .expect("run should complete after shedding only this turn's tail");

    assert_messages_byte_identical(&result.messages[..prefix.len()], prefix.as_slice());
    assert!(
        result.messages[prefix.len()..].iter().any(|message| {
            message.parts.iter().any(|part| {
                matches!(part, Part::ToolResult { content, .. } if content.starts_with("[earlier tool output elided"))
            })
        }),
        "the turn tail should have been shed to satisfy the budget"
    );
}

/// One assistant turn that calls `_return_output` with the given raw args
/// string, then ends on `ToolUse`.
fn return_output_turn(args: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::ToolCallStart {
            id: "ret-1".into(),
            name: "_return_output".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "ret-1".into(),
            fragment: args.into(),
        },
        StreamEvent::ToolCallEnd { id: "ret-1".into() },
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::ToolUse),
        },
    ]
}

/// Drain an agent stream into the `FinalOutput` (if any) and the list of
/// error strings emitted.
async fn drain<O: Clone>(mut rx: mpsc::Receiver<RunEvent<O>>) -> (Option<O>, Vec<String>) {
    let mut output = None;
    let mut errors = Vec::new();
    while let Some(event) = rx.recv().await {
        match event {
            RunEvent::FinalOutput(output_value) => output = Some(output_value),
            RunEvent::Error(error) => errors.push(error.to_string()),
            _ => {}
        }
    }
    (output, errors)
}

#[tokio::test]
async fn valid_structured_output_yields_final_output_and_done() {
    let model = ScriptedModel::new(vec![return_output_turn(r#"{"answer":"hi"}"#)]);
    let agent = Arc::new(
        Runner::<(), TestOutput>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .build()
            .expect("test agent has a model"),
    );
    let result = agent
        .run_request((), RunRequest::prompt("go"))
        .await
        .expect("run should succeed");
    assert_eq!(
        *result.output().expect("the run finished"),
        TestOutput {
            answer: "hi".into()
        }
    );
}

#[tokio::test]
async fn invalid_then_valid_output_repairs_and_reinvokes_model() {
    // First turn: schema-invalid args (`answer` missing). Second turn:
    // valid. With a repair budget of 2 the loop must NOT abort — it should
    // re-invoke the model and inject a repair user-message in between.
    let model = ScriptedModel::new(vec![
        return_output_turn(r#"{"wrong":"field"}"#),
        return_output_turn(r#"{"answer":"fixed"}"#),
    ]);
    let calls = model.calls.clone();
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<(), TestOutput>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .max_repair_attempts(2)
            .build()
            .expect("test agent has a model"),
    );

    let result = agent
        .run_request((), RunRequest::prompt("go"))
        .await
        .expect("repair should recover a valid output");
    assert_eq!(
        *result.output().expect("the run finished"),
        TestOutput {
            answer: "fixed".into()
        }
    );

    // The model was re-invoked (two calls, not one).
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "the model must be re-invoked for the repair attempt"
    );

    // The SECOND request carried an injected repair user-message naming the
    // `_return_output` schema requirement.
    let reqs = requests.lock().expect("requests");
    assert_eq!(reqs.len(), 2, "expected exactly two model requests");
    let second = &reqs[1];
    let injected = second.messages.iter().any(|message| {
        matches!(message.role, Role::User)
            && message.text_content().contains("_return_output")
            && message.text_content().contains("schema")
    });
    assert!(
        injected,
        "the retry request must contain a repair user-message about the schema"
    );
    // Transcript validity: the assistant turn's `_return_output` ToolCall is
    // paired with a ToolResult in the retry request (no orphaned tool_use).
    let paired = second.messages.iter().any(|message| {
        message
            .parts
            .iter()
            .any(|part| matches!(part, Part::ToolResult { call_id, .. } if call_id == "ret-1"))
    });
    assert!(
        paired,
        "the invalid _return_output call must be paired with a ToolResult"
    );
}

#[tokio::test]
async fn invalid_output_with_zero_budget_preserves_output_parse_error() {
    // Neutrality: with the default budget (0) an invalid `_return_output`
    // aborts with OutputParse exactly as before — no retry.
    let model = ScriptedModel::new(vec![return_output_turn(r#"{"wrong":"field"}"#)]);
    let calls = model.calls.clone();
    let agent = Arc::new(
        Runner::<(), TestOutput>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .build()
            .expect("test agent has a model"),
    );

    let result = agent.run_request((), RunRequest::prompt("go")).await;
    match result {
        Err(RunError::OutputParse { .. }) => {}
        Ok(_) => panic!("invalid output with no budget must error, not succeed"),
        Err(other) => panic!("expected OutputParse, got {other:?}"),
    }
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "no repair budget → model called exactly once"
    );
}

#[tokio::test]
async fn finish_call_coerces_stringified_array_instead_of_repairing() {
    // A weak model emits the array field as a JSON-encoded STRING. The
    // finish-call coercion must parse it to a real array and accept the
    // output on the FIRST call — no wasted repair. (Strict serde would
    // otherwise reject "invalid type: string, expected a sequence".)
    let model = ScriptedModel::new(vec![return_output_turn(r#"{"items": "[\"a\", \"b\"]"}"#)]);
    let calls = model.calls.clone();
    let agent = Arc::new(
        Runner::<(), ListOutput>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .max_repair_attempts(2)
            .build()
            .expect("test agent has a model"),
    );
    let result = agent
        .run_request((), RunRequest::prompt("go"))
        .await
        .expect("a stringified array must be coerced, not rejected");
    assert_eq!(
        *result.output().expect("the run finished"),
        ListOutput {
            items: vec!["a".into(), "b".into()]
        }
    );
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "coercion must accept on the first call — no repair round-trip"
    );
}

#[tokio::test]
async fn missing_return_output_call_repairs_then_aborts_by_budget() {
    // use_structured but the model ends a turn with NO `_return_output`
    // call (just text). With budget >= 1 a retry is injected; the scripted
    // model keeps emitting text-only turns, so once the budget is spent the
    // run falls back to today's "did not call _return_output" error.
    let text_turn = vec![
        StreamEvent::TextDelta("no tool here".into()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        },
    ];
    let model = ScriptedModel::new(vec![text_turn.clone(), text_turn.clone()]);
    let calls = model.calls.clone();
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<(), TestOutput>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .max_repair_attempts(1)
            .build()
            .expect("test agent has a model"),
    );

    let (rx, handle) = agent.run_stream((), "go", vec![]);
    let (output, errors) = drain(rx).await;
    let _ = handle.await;

    assert!(output.is_none(), "no valid output was ever produced");
    assert!(
        errors.iter().any(|error| error.contains("_return_output")),
        "after the budget is spent the legacy missing-_return_output error must surface"
    );
    // One retry injected → model invoked twice.
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        2,
        "one repair attempt → two model calls"
    );
    let reqs = requests.lock().expect("requests");
    let nudged = reqs[1].messages.iter().any(|message| {
        matches!(message.role, Role::User) && message.text_content().contains("_return_output")
    });
    assert!(
        nudged,
        "the retry must nudge the model to call _return_output"
    );
}

#[tokio::test]
async fn missing_return_output_call_zero_budget_is_neutral() {
    let text_turn = vec![
        StreamEvent::TextDelta("no tool here".into()),
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::EndTurn),
        },
    ];
    let model = ScriptedModel::new(vec![text_turn]);
    let calls = model.calls.clone();
    let agent = Arc::new(
        Runner::<(), TestOutput>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .build()
            .expect("test agent has a model"),
    );

    let (rx, handle) = agent.run_stream((), "go", vec![]);
    let (output, errors) = drain(rx).await;
    let _ = handle.await;

    assert!(output.is_none());
    assert!(
        errors
            .iter()
            .any(|error| error == "model did not call _return_output"),
        "zero budget preserves the exact legacy error string"
    );
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "no budget → exactly one call"
    );
}

#[tokio::test]
async fn real_tool_then_return_output_completes_normally() {
    use std::sync::atomic::{AtomicU32, Ordering};

    // Turn 1: call a real tool. Turn 2: call `_return_output`. The normal
    // multi-turn tool-use-then-structured-output flow must stay intact: the
    // tool runs once and the structured output returns.
    let tool_turn = vec![
        StreamEvent::ToolCallStart {
            id: "call-1".into(),
            name: "noop".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "call-1".into(),
            fragment: "{}".into(),
        },
        StreamEvent::ToolCallEnd {
            id: "call-1".into(),
        },
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::ToolUse),
        },
    ];
    let model = ScriptedModel::new(vec![tool_turn, return_output_turn(r#"{"answer":"done"}"#)]);

    let tool_calls = Arc::new(AtomicU32::new(0));
    let noop = Tool::from_def(
        ToolDef::new("noop", "test tool", serde_json::json!({"type": "object"})),
        |deps: Arc<AtomicU32>, _args| {
            Box::pin(async move {
                deps.fetch_add(1, Ordering::SeqCst);
                Ok::<_, String>("ok".to_string())
            })
        },
    )
    .read_only();

    let agent = Arc::new(
        Runner::<Arc<AtomicU32>, TestOutput>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(noop)
            .max_repair_attempts(2)
            .build()
            .expect("test agent has a model"),
    );

    let result = agent
        .run_request(tool_calls.clone(), RunRequest::prompt("go"))
        .await
        .expect("tool-then-return flow should succeed");
    assert_eq!(
        *result.output().expect("the run finished"),
        TestOutput {
            answer: "done".into()
        }
    );
    assert_eq!(
        tool_calls.load(Ordering::SeqCst),
        1,
        "the real tool must run exactly once"
    );
}

/// The kinds of nudge a structured run says, in order, with their texts.
async fn structured_nudges(turns: Vec<Vec<StreamEvent>>) -> Vec<(crate::NudgeKind, String)> {
    let agent = Arc::new(
        Runner::<(), TestOutput>::builder()
            .model_arc(Arc::new(ScriptedModel::new(turns)))
            .system_prompt("sys")
            .max_repair_attempts(2)
            .build()
            .expect("test agent has a model"),
    );
    let (mut rx, handle) = agent.run_stream((), "go", vec![]);
    let mut said = Vec::new();
    while let Some(event) = rx.recv().await {
        if let RunEvent::Nudged { kind, text, .. } = event {
            said.push((kind, text.unwrap_or_default()));
        }
    }
    let _ = handle.await;
    said
}

/// A structured run's reply that calls no tool is asked again, and says so.
#[tokio::test]
async fn a_structured_reply_with_no_output_call_says_structured_repair() {
    let said = structured_nudges(vec![
        text_turn("here is my answer"),
        return_output_turn(r#"{"answer":"hi"}"#),
    ])
    .await;
    assert_eq!(
        said,
        [(
            crate::NudgeKind::StructuredRepair,
            "You must call the `_return_output` tool with your final structured output."
                .to_string()
        )]
    );
}

/// An output that does not match the schema is asked again, and says so with
/// the error the model is sent.
#[tokio::test]
async fn an_output_off_its_schema_says_schema_repair() {
    let said = structured_nudges(vec![
        return_output_turn(r#"{"wrong":"field"}"#),
        return_output_turn(r#"{"answer":"fixed"}"#),
    ])
    .await;
    assert_eq!(said.len(), 1, "{said:?}");
    assert_eq!(said[0].0, crate::NudgeKind::SchemaRepair);
    assert!(
        said[0]
            .1
            .starts_with("Your `_return_output` call did not match the required JSON schema."),
        "{said:?}"
    );
}

/// The text of the notice-shaped user messages `requests` carried, newest
/// request last.
fn notices_in(requests: &[CompletionRequest]) -> Vec<String> {
    requests
        .iter()
        .flat_map(|request| &request.messages)
        .filter(|message| message.role == Role::User)
        .map(Message::text_content)
        .filter(|text| text.starts_with("<lulu_notice kind=\""))
        .collect()
}

/// Both repair kinds reach the model as lulu's own note under the one label,
/// whole, in the user's role.
#[tokio::test]
async fn the_repair_notes_are_labelled() {
    for (kind, turns) in [
        (
            "structured_repair",
            vec![
                text_turn("here is my answer"),
                return_output_turn(r#"{"answer":"hi"}"#),
            ],
        ),
        (
            "schema_repair",
            vec![
                return_output_turn(r#"{"wrong":"field"}"#),
                return_output_turn(r#"{"answer":"fixed"}"#),
            ],
        ),
    ] {
        let model = ScriptedModel::new(turns);
        let requests = model.requests.clone();
        let agent = Arc::new(
            Runner::<(), TestOutput>::builder()
                .model_arc(Arc::new(model))
                .system_prompt("sys")
                .max_repair_attempts(2)
                .build()
                .expect("test agent has a model"),
        );
        agent
            .run_request((), RunRequest::prompt("go"))
            .await
            .expect("the run ends");
        let requests = requests.lock().unwrap().clone();
        let notices = notices_in(&requests[1..]);
        assert_eq!(notices.len(), 1, "{kind}: {notices:?}");
        assert!(
            notices[0].starts_with(&format!("<lulu_notice kind=\"{kind}\">\n"))
                && notices[0].ends_with("\n</lulu_notice>"),
            "{kind}: {}",
            notices[0]
        );
    }
}

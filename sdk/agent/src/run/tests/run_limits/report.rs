//! Run-limit tests of the written report at the iteration limit, and of a report cut short.

use super::*;

/// The report the run writes when the model gives none lists the gates a long
/// audit ran, though thirty polls came after them: what only looked goes out of
/// the record before what ran.
#[tokio::test]
async fn the_written_report_keeps_the_gates_when_many_polls_follow() {
    let bash = fixed_tool(
        "bash",
        false,
        r#"{"code":"ok","summary":"exit=0: ok"}"#.into(),
        Arc::default(),
    );
    let mut turns = Vec::new();
    for gate in ["cargo clippy", "cargo deny check", "cargo test"] {
        turns.push(call_turn(
            &format!("g{}", turns.len()),
            "bash",
            &serde_json::json!({ "command": gate }).to_string(),
        ));
    }
    for poll in 0..30 {
        turns.push(call_turn(
            &format!("p{poll}"),
            "bash",
            &serde_json::json!({ "command": format!("sleep 1; tail -n {} job.log", poll + 1) })
                .to_string(),
        ));
    }
    // After the cap the model still calls instead of reporting.
    for held in 0..3 {
        turns.push(call_turn(
            &format!("h{held}"),
            "bash",
            r#"{"command":"ls"}"#,
        ));
    }
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(ScriptedModel::new(turns)))
            .system_prompt("sys")
            .tool(bash)
            .capabilities(vec![Arc::new(AllowEverything) as Arc<dyn Capability>])
            .max_iterations(33)
            .build()
            .expect("test agent has a model"),
    );
    let result = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("audit"))
        .await
        .expect("the run ends");
    let RunEnd::Incomplete(ending) = &result.end else {
        panic!("incomplete: {:?}", result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::IterationCap);
    let report = result
        .new_messages
        .last()
        .map(Message::text_content)
        .unwrap_or_default();
    for gate in ["cargo clippy", "cargo deny check", "cargo test"] {
        assert!(report.contains(gate), "{gate} is in the report: {report}");
    }
    assert!(report.contains("tail -n 30"), "the newest poll: {report}");
}

/// At the iteration limit the model is asked for a report with a message at the
/// end of the request and keeps its tools. A call it makes anyway is held
/// (answered, not run), it is asked again, and what it then writes is the
/// turn's last message.
#[tokio::test]
async fn at_the_step_limit_the_model_reports_and_a_call_it_still_makes_is_held() {
    use std::sync::atomic::{AtomicU32, Ordering};
    let ran = Arc::new(AtomicU32::new(0));
    let noop = fixed_tool(
        "noop",
        true,
        r#"{"code":"ok","summary":"noop ran"}"#.into(),
        ran.clone(),
    );
    let model = ScriptedModel::new(vec![
        call_turn("c1", "noop", "{}"),
        call_turn("c2", "noop", r#"{"again":true}"#),
        text_turn("\n\nFound: noop ran. Left: nothing.\n\n"),
    ]);
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(noop)
            .max_iterations(1)
            .build()
            .expect("test agent has a model"),
    );

    let result = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("the run ends");

    assert_eq!(ran.load(Ordering::SeqCst), 1, "the held call did not run");
    let RunEnd::Incomplete(ending) = &result.end else {
        panic!("incomplete: {:?}", result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::IterationCap);
    assert_eq!(ending.promised, "1");
    let last = result.new_messages.last().expect("the report");
    assert_eq!(
        last.text_content().trim(),
        "Found: noop ran. Left: nothing."
    );

    let requests = requests.lock().unwrap();
    assert_eq!(requests.len(), 3);
    assert!(
        requests[1].tools.iter().any(|tool| tool.name == "noop"),
        "the schemas stay, so the start of the request does"
    );
    let told = requests[1]
        .messages
        .last()
        .map(Message::text_content)
        .unwrap_or_default();
    assert!(
        told.starts_with(
            "<lulu_notice kind=\"final_report\">\nYou have used all 1 steps of this turn"
        ),
        "{told}"
    );
    assert!(
        tool_results_of(&requests[2])
            .iter()
            .any(|body| body.contains("step limit reached, report now")),
        "the held call is answered"
    );
}

/// The calls and results of a request, as ids.
fn call_and_result_ids(request: &CompletionRequest) -> (Vec<String>, Vec<String>) {
    let parts = request.messages.iter().flat_map(|message| &message.parts);
    let calls = parts
        .clone()
        .filter_map(|part| match part {
            Part::ToolCall { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect();
    let results = parts
        .filter_map(|part| match part {
            Part::ToolResult { call_id, .. } => Some(call_id.clone()),
            _ => None,
        })
        .collect();
    (calls, results)
}

/// A step-limit run with a `noop` tool whose second request (the report's)
/// is `report`, then the `rest`.
async fn report_run(
    report: Vec<StreamEvent>,
    rest: Vec<Vec<StreamEvent>>,
    silent: bool,
) -> (RunResult<String>, Vec<CompletionRequest>) {
    use std::sync::atomic::AtomicU32;
    let noop = fixed_tool(
        "noop",
        true,
        r#"{"code":"ok","summary":"noop ran"}"#.into(),
        Arc::new(AtomicU32::new(0)),
    );
    let mut turns = vec![call_turn("c1", "noop", "{}"), report];
    turns.extend(rest);
    let mut model = ScriptedModel::new(turns);
    if silent {
        model = model
            .with_stream_watchdog(model::StreamWatchdog {
                silence_secs: Some(5),
                hard_limit_secs: None,
            })
            .silent_after(1);
    }
    let requests = model.requests.clone();
    let agent = Arc::new(
        Runner::<CapabilityContext, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(noop)
            .max_iterations(1)
            .build()
            .expect("test agent has a model"),
    );
    let result = agent
        .run_request(CapabilityContext::detached(), RunRequest::prompt("go"))
        .await
        .expect("the run ends");
    let requests = requests.lock().unwrap().clone();
    (result, requests)
}

/// The report is cut at the length limit while a second call is half written:
/// the whole call is held and answered as any call after the report was
/// asked for, and the half-written one is not sent back (with arguments it
/// never finished).
#[tokio::test]
async fn a_report_cut_in_a_call_holds_the_whole_calls_and_drops_the_half_written_one() {
    let mut report = vec![
        StreamEvent::ToolCallStart {
            id: "c2".into(),
            name: "noop".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "c2".into(),
            fragment: "{}".into(),
        },
        StreamEvent::ToolCallEnd { id: "c2".into() },
        StreamEvent::ToolCallStart {
            id: "c3".into(),
            name: "noop".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "c3".into(),
            fragment: r#"{"again": ""#.into(),
        },
    ];
    report.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::MaxTokens),
    });
    let (result, requests) = report_run(
        report,
        vec![text_turn("Found: noop ran. Left: nothing.")],
        false,
    )
    .await;

    let RunEnd::Incomplete(ending) = &result.end else {
        panic!("incomplete: {:?}", result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::IterationCap);
    assert_eq!(requests.len(), 3, "the report is asked for again");
    let (calls, results) = call_and_result_ids(&requests[2]);
    assert_eq!(
        calls,
        ["c1", "c2"],
        "the half-written call is not sent back"
    );
    assert_eq!(results, ["c1", "c2"]);
    assert!(
        tool_results_of(&requests[2])
            .iter()
            .any(|body| body.contains("step limit reached, report now")),
        "the whole call is held"
    );
    assert_eq!(
        result.new_messages.last().unwrap().text_content().trim(),
        "Found: noop ran. Left: nothing."
    );
}

/// A report cut at the length limit with a half-written call and nothing
/// whole: no call is recorded, and the turn ends on the run's own summary
/// (the half report is not the report).
#[tokio::test]
async fn a_report_cut_with_no_whole_call_ends_on_the_written_summary() {
    let report = vec![
        StreamEvent::TextDelta("Found so far: ".into()),
        StreamEvent::ToolCallStart {
            id: "c2".into(),
            name: "noop".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: "c2".into(),
            fragment: r#"{"again": ""#.into(),
        },
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::MaxTokens),
        },
    ];
    let (result, requests) = report_run(report, Vec::new(), false).await;

    let RunEnd::Incomplete(ending) = &result.end else {
        panic!("incomplete: {:?}", result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::IterationCap);
    assert_eq!(requests.len(), 2, "no further request");
    let ids: Vec<String> = result
        .new_messages
        .iter()
        .flat_map(|message| &message.parts)
        .filter_map(|part| match part {
            Part::ToolCall { id, .. } => Some(id.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(ids, ["c1"], "the cut call is not in the conversation");
    let last = result.new_messages.last().expect("a last message");
    assert!(
        last.text_content().contains("gave no report"),
        "the run's own summary closes the turn: {}",
        last.text_content()
    );
}

/// A report whose stream goes silent partway is cut by the watchdog; the
/// words that arrived are not taken for the report.
#[tokio::test(start_paused = true)]
async fn a_report_cut_by_silence_is_not_taken_as_the_report() {
    let report = vec![StreamEvent::TextDelta("Found: the first half of".into())];
    let (result, requests) = report_run(report, Vec::new(), true).await;

    let RunEnd::Incomplete(ending) = &result.end else {
        panic!("incomplete: {:?}", result.end);
    };
    assert_eq!(ending.reason, IncompleteReason::IterationCap);
    assert_eq!(requests.len(), 2);
    let last = result.new_messages.last().expect("a last message");
    assert!(
        last.text_content().contains("gave no report"),
        "{}",
        last.text_content()
    );
}

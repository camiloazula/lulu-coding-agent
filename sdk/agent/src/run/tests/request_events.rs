//! Each request the run sends is bounded by `RequestStart` and `RequestEnd`,
//! numbered as its iteration, with its own usage, how its stream ended and
//! the stop reason; the calls its reply makes come after its end. (A cut or
//! a repeat stopped by the run, and a refusal sent again after a compaction,
//! are pinned beside their own guards: `thinking_cutoff`, `thinking_repeat`,
//! `repeat_cutoff`, `in_turn_compaction`.)

use super::*;

fn noop() -> Tool<()> {
    Tool::from_def(
        ToolDef::new("noop", "test tool", serde_json::json!({"type": "object"})),
        |_deps: (), _args| Box::pin(async { Ok::<_, String>("ok".to_string()) }),
    )
    .read_only()
}

fn runner(model: ScriptedModel) -> Arc<Runner<(), String>> {
    Arc::new(
        Runner::<(), String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(noop())
            .build()
            .expect("test agent has a model"),
    )
}

/// Every event of a run on `model`, to its end.
async fn events_of(model: ScriptedModel) -> Vec<RunEvent<String>> {
    let (mut rx, handle) = runner(model).run_stream((), "go", vec![]);
    let mut events = Vec::new();
    while let Some(event) = rx.recv().await {
        events.push(event);
    }
    let _ = handle.await;
    events
}

#[tokio::test]
async fn each_request_has_its_start_and_its_end_with_its_own_usage() {
    let mut first = call_turn("c1", "noop", "{}");
    first.pop();
    first.push(StreamEvent::Done {
        usage: Usage {
            input_tokens: 900,
            output_tokens: 12,
            cache_read_tokens: 0,
            cache_creation_tokens: 900,
        },
        stop: Some(StopReason::ToolUse),
    });
    let second = vec![
        StreamEvent::TextDelta("done".into()),
        StreamEvent::Done {
            usage: Usage {
                input_tokens: 1_000,
                output_tokens: 3,
                cache_read_tokens: 900,
                cache_creation_tokens: 100,
            },
            stop: Some(StopReason::EndTurn),
        },
    ];
    let events = events_of(ScriptedModel::new(vec![first, second])).await;
    let mut seen = Vec::new();
    for event in &events {
        match event {
            RunEvent::RequestStart { n, model, .. } => {
                assert!(!model.is_empty());
                seen.push(format!("start {n}"));
            }
            RunEvent::RequestEnd {
                n,
                ending,
                usage,
                cache_reported,
                usage_reported,
                first_token_ms,
                stop,
                broke,
            } => {
                assert!(first_token_ms.is_some(), "the model began answering");
                assert!(cache_reported, "the closing frame reported it");
                assert!(usage_reported, "and it carried a count");
                assert_eq!(*broke, None, "the stream did not break");
                seen.push(format!(
                    "end {n} {ending:?}: {} in, {} out, {} read, {} written, {}",
                    usage.input_tokens,
                    usage.output_tokens,
                    usage.cache_read_tokens,
                    usage.cache_creation_tokens,
                    stop.as_ref().map_or("unreported", StopReason::as_str),
                ));
            }
            RunEvent::ToolStart { call_id, .. } => seen.push(format!("call {call_id}")),
            _ => {}
        }
    }
    assert_eq!(
        seen,
        [
            "start 1",
            "end 1 Answered: 900 in, 12 out, 0 read, 900 written, tool_use",
            "call c1",
            "start 2",
            "end 2 Answered: 1000 in, 3 out, 900 read, 100 written, end_turn",
        ]
    );
    // The run's total is its tokens in and out; the cache stays with each
    // request.
    let total = events
        .iter()
        .find_map(|event| match event {
            RunEvent::Done { usage } => Some(usage.clone()),
            _ => None,
        })
        .expect("the run is done");
    assert_eq!((total.input_tokens, total.output_tokens), (1_900, 15));
    assert_eq!(
        (total.cache_read_tokens, total.cache_creation_tokens),
        (0, 0)
    );
}

/// A request the server fails ends `Failed`; no other is sent.
#[tokio::test]
async fn a_server_error_ends_its_request_failed() {
    let events = events_of(ScriptedModel::new(vec![text_turn("unused")]).failing(&[0])).await;
    assert_eq!(endings(&events), [(1, RequestEnding::Failed)]);
}

/// A stream that breaks mid-call ends `Failed`, and the request sent again
/// is the next one.
#[tokio::test]
async fn a_broken_stream_sent_again_is_the_next_request() {
    let model = ScriptedModel::new(vec![
        call_turn("c1", "noop", "{}"),
        call_turn("c1", "noop", "{}"),
        text_turn("done"),
    ])
    .truncating(&[0]);
    let events = events_of(model).await;
    assert_eq!(
        endings(&events),
        [
            (1, RequestEnding::Failed),
            (2, RequestEnding::Answered),
            (3, RequestEnding::Answered)
        ]
    );
}

/// A run cancelled while its request streams sends no end for it.
#[tokio::test]
async fn a_cancelled_request_sends_no_end() {
    let (mut rx, handle) = runner(ScriptedModel::new(vec![text_turn("unused")]).hanging(&[0]))
        .run_stream((), "go", vec![]);
    loop {
        match rx.recv().await {
            Some(RunEvent::RequestStart { n: 1, .. }) => break,
            Some(_) => {}
            None => panic!("the request starts"),
        }
    }
    handle.abort();
    let mut rest = Vec::new();
    while let Some(event) = rx.recv().await {
        rest.push(event);
    }
    assert!(endings(&rest).is_empty());
}

//! Each request the run sends is bounded by `RequestStart` and `RequestEnd`,
//! numbered as its iteration, with its own usage and stop reason; the calls
//! its reply makes come after its end.

use super::*;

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
    let noop = Tool::from_def(
        ToolDef::new("noop", "test tool", serde_json::json!({"type": "object"})),
        |_deps: (), _args| Box::pin(async { Ok("ok".to_string()) }),
    )
    .read_only();
    let agent = Arc::new(
        Runner::<(), String>::builder()
            .model_arc(Arc::new(ScriptedModel::new(vec![first, second])))
            .system_prompt("sys")
            .tool(noop)
            .build()
            .expect("test agent has a model"),
    );

    let (mut rx, handle) = agent.run_stream((), "go", vec![]);
    let mut seen = Vec::new();
    while let Some(event) = rx.recv().await {
        match event {
            RunEvent::RequestStart { n, model } => {
                assert!(!model.is_empty());
                seen.push(format!("start {n}"));
            }
            RunEvent::RequestEnd {
                n,
                usage,
                first_token_ms,
                stop,
            } => {
                assert!(first_token_ms.is_some(), "the model began answering");
                seen.push(format!(
                    "end {n}: {} in, {} out, {} read, {} written, {}",
                    usage.input_tokens,
                    usage.output_tokens,
                    usage.cache_read_tokens,
                    usage.cache_creation_tokens,
                    stop.map_or("unreported", |stop| stop.as_str()),
                ));
            }
            RunEvent::ToolStart { call_id, .. } => seen.push(format!("call {call_id}")),
            _ => {}
        }
    }
    let _ = handle.await;
    assert_eq!(
        seen,
        [
            "start 1",
            "end 1: 900 in, 12 out, 0 read, 900 written, tool_use",
            "call c1",
            "start 2",
            "end 2: 1000 in, 3 out, 900 read, 100 written, end_turn",
        ]
    );
}

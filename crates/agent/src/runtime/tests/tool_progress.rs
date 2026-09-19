use super::*;

#[tokio::test]
async fn redundant_result_is_swapped_for_a_nudge() {
    use std::sync::atomic::{AtomicU32, Ordering};

    // Each turn calls `noop` with DIFFERENT args, so the (name, args)
    // signature guard never fires — isolating the result-equality guard,
    // which keys on the (constant) result body.
    fn noop_turn(call_id: &str, args: &str) -> Vec<StreamEvent> {
        vec![
            StreamEvent::ToolCallStart {
                id: call_id.into(),
                name: "noop".into(),
            },
            StreamEvent::ToolCallArgsDelta {
                id: call_id.into(),
                fragment: args.into(),
            },
            StreamEvent::ToolCallEnd { id: call_id.into() },
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::ToolUse),
            },
        ]
    }

    let turns = vec![
        noop_turn("c0", "{\"n\":0}"),
        noop_turn("c1", "{\"n\":1}"),
        vec![
            StreamEvent::TextDelta("done".into()),
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::EndTurn),
            },
        ],
    ];
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let calls = Arc::new(AtomicU32::new(0));
    // A constant body well above REDUNDANT_RESULT_MIN_BYTES so the
    // size-gated result-equality guard applies (small bodies are exempt —
    // see `small_identical_result_is_not_deduped`).
    let noop = Tool::from_def(
        ToolDef::new("noop", "test tool", serde_json::json!({"type": "object"})),
        |deps: Arc<AtomicU32>, _args| {
            Box::pin(async move {
                deps.fetch_add(1, Ordering::SeqCst);
                Ok("CONSTANT-RESULT-".repeat(40))
            })
        },
    )
    .read_only();

    let agent = Arc::new(
        Agent::<Arc<AtomicU32>, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(noop)
            .max_iterations(10)
            .build()
            .expect("test agent has a model"),
    );

    let (mut rx, handle) = agent.run_stream(calls.clone(), "go", vec![]);
    while rx.recv().await.is_some() {}
    let _ = handle.await;

    // Varying args ⇒ the signature guard never fired, so BOTH calls
    // executed — proving the result guard swaps the body, it does NOT block.
    assert!(
        calls.load(Ordering::SeqCst) >= 2,
        "varying-arg calls must still execute"
    );

    // The 2nd identical RESULT was swapped for the redundancy nudge in the
    // history the model saw on a later request.
    let reqs = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let saw_nudge = reqs.iter().flat_map(|r| r.messages.iter()).any(|m| {
        m.parts.iter().any(|p| {
            matches!(p, Part::ToolResult { content, .. } if content.contains("redundant result"))
        })
    });
    assert!(
        saw_nudge,
        "redundant result must be replaced by the nudge in history"
    );
}

#[tokio::test]
async fn small_identical_result_is_not_deduped() {
    use std::sync::atomic::AtomicU32;

    // Models a real false-positive risk: two DISTINCT searches that both
    // return a small, byte-identical zero-hit envelope (the envelope encodes
    // scope, not the query). The size-gated result guard must NOT treat the
    // 2nd as redundant — "foo absent" and "bar absent" are distinct facts.
    fn search_turn(call_id: &str, args: &str) -> Vec<StreamEvent> {
        vec![
            StreamEvent::ToolCallStart {
                id: call_id.into(),
                name: "text_search".into(),
            },
            StreamEvent::ToolCallArgsDelta {
                id: call_id.into(),
                fragment: args.into(),
            },
            StreamEvent::ToolCallEnd { id: call_id.into() },
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::ToolUse),
            },
        ]
    }

    let turns = vec![
        search_turn("c0", "{\"pattern\":\"foo\"}"),
        search_turn("c1", "{\"pattern\":\"bar\"}"),
        vec![
            StreamEvent::TextDelta("done".into()),
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::EndTurn),
            },
        ],
    ];
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    // A small (< REDUNDANT_RESULT_MIN_BYTES) zero-hit body, identical
    // regardless of the (differing) query — exactly the collision the size
    // gate must let through.
    let search = Tool::from_def(
        ToolDef::new(
            "text_search",
            "test search",
            serde_json::json!({"type": "object"}),
        ),
        |_deps: Arc<AtomicU32>, _args| {
            Box::pin(async move { Ok("{\"code\":\"ok\",\"summary\":\"0 hit(s)\"}".to_string()) })
        },
    );

    let agent = Arc::new(
        Agent::<Arc<AtomicU32>, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(search)
            .max_iterations(10)
            .build()
            .expect("test agent has a model"),
    );

    let (mut rx, handle) = agent.run_stream(Arc::new(AtomicU32::new(0)), "go", vec![]);
    while rx.recv().await.is_some() {}
    let _ = handle.await;

    // The 2nd distinct zero-hit search must reach the model UNCHANGED — no
    // "redundant result" nudge anywhere in the history it saw.
    let reqs = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let saw_nudge = reqs.iter().flat_map(|r| r.messages.iter()).any(|m| {
        m.parts.iter().any(|p| {
            matches!(p, Part::ToolResult { content, .. } if content.contains("redundant result"))
        })
    });
    assert!(
        !saw_nudge,
        "a small zero-hit result must never be deduped — distinct absences are distinct facts"
    );
}

#[tokio::test]
async fn convergence_nudge_injected_once_after_threshold_gathering_calls() {
    use std::sync::atomic::{AtomicU32, Ordering};

    // CONVERGENCE_NUDGE_THRESHOLD distinct `read` turns (distinct paths, so
    // the signature repeat guard never trips and the read tool returns
    // distinct content per path so the result guard doesn't swap). Isolates
    // the convergence counter, which keys on gathering VOLUME.
    fn read_turn(call_id: &str, args: &str) -> Vec<StreamEvent> {
        vec![
            StreamEvent::ToolCallStart {
                id: call_id.into(),
                name: "read".into(),
            },
            StreamEvent::ToolCallArgsDelta {
                id: call_id.into(),
                fragment: args.into(),
            },
            StreamEvent::ToolCallEnd { id: call_id.into() },
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::ToolUse),
            },
        ]
    }

    let turns: Vec<Vec<StreamEvent>> = (0..CONVERGENCE_NUDGE_THRESHOLD)
        .map(|i| read_turn(&format!("call-{i}"), &format!("{{\"path\":\"f{i}.rs\"}}")))
        .collect();
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let calls = Arc::new(AtomicU32::new(0));
    let read = Tool::from_def(
        ToolDef::new("read", "test read", serde_json::json!({"type": "object"})),
        |deps: Arc<AtomicU32>, args| {
            Box::pin(async move {
                deps.fetch_add(1, Ordering::SeqCst);
                let path = args
                    .get("path")
                    .and_then(|p| p.as_str())
                    .unwrap_or("?")
                    .to_string();
                Ok(format!("contents of {path}"))
            })
        },
    );

    let agent = Arc::new(
        Agent::<Arc<AtomicU32>, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(read)
            .max_iterations(50)
            .build()
            .expect("test agent has a model"),
    );

    let (mut rx, handle) = agent.run_stream(calls.clone(), "go", vec![]);
    while rx.recv().await.is_some() {}
    let _ = handle.await;

    // The reminder must appear exactly once in the LAST request's history —
    // proving it's injected (after the threshold) and latched (never twice;
    // a failed latch would leave two copies in the final history).
    let reqs = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let nudges = reqs.last().map_or(0, |r| {
        r.messages
            .iter()
            .filter(|m| {
                matches!(m.role, Role::User) && m.text_content().contains("Stop gathering now")
            })
            .count()
    });
    assert_eq!(
        nudges, 1,
        "convergence nudge must be injected exactly once after the threshold"
    );
}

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
        Runner::<Arc<AtomicU32>, String>::builder()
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
        Runner::<Arc<AtomicU32>, String>::builder()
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
async fn the_gathering_notice_is_given_once_at_two_thirds_of_the_budget() {
    use std::sync::atomic::{AtomicU32, Ordering};

    // GATHERING_NOTICE_AT distinct `read` turns (distinct paths, so the
    // signature repeat guard never trips and the read tool returns distinct
    // content per path so the result guard doesn't swap). Isolates the
    // gathering counter, which keys on gathering VOLUME.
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

    let turns: Vec<Vec<StreamEvent>> = (0..GATHERING_NOTICE_AT + 3)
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
        Runner::<Arc<AtomicU32>, String>::builder()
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

    // The notice must appear exactly once in the LAST request's history —
    // proving it's injected (at two thirds) and latched (never twice; a
    // failed latch would leave a copy for each call after it), with the
    // count made and the count left.
    let reqs = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let notices: Vec<String> = reqs.last().map_or_else(Vec::new, |r| {
        r.messages
            .iter()
            .filter(|m| matches!(m.role, Role::User))
            .map(Message::text_content)
            .filter(|text| text.contains(NOTICE_MARK))
            .collect()
    });
    let (made, left) = (GATHERING_NOTICE_AT, GATHERING_BUDGET - GATHERING_NOTICE_AT);
    assert_eq!(
        notices,
        [format!(
            "You have made {made} read and search calls since your last change; {left} more \
             will run. Use them for what you still need, then make your change or answer."
        )],
        "the notice is given exactly once, at {GATHERING_NOTICE_AT} calls"
    );
    // Not before: the first request that carries it is the one after the
    // call that made the count.
    let first = reqs.iter().position(|r| {
        r.messages
            .iter()
            .any(|m| matches!(m.role, Role::User) && m.text_content().contains(NOTICE_MARK))
    });
    assert_eq!(first, Some(GATHERING_NOTICE_AT as usize));
}

/// What every gathering notice contains.
const NOTICE_MARK: &str = "read and search calls since your last change";

/// A `bash` turn, scripted the way a weak model explores: `cat` after `cat`
/// with a fresh path each time, so neither dedup guard trips.
fn bash_turn(call_id: &str, command: &str) -> Vec<StreamEvent> {
    vec![
        StreamEvent::ToolCallStart {
            id: call_id.into(),
            name: "bash".into(),
        },
        StreamEvent::ToolCallArgsDelta {
            id: call_id.into(),
            fragment: serde_json::json!({ "command": command }).to_string(),
        },
        StreamEvent::ToolCallEnd { id: call_id.into() },
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::ToolUse),
        },
    ]
}

fn echo_bash_tool() -> Tool<Arc<std::sync::atomic::AtomicU32>> {
    use std::sync::atomic::Ordering;
    Tool::from_def(
        ToolDef::new("bash", "test bash", serde_json::json!({"type": "object"})),
        |deps: Arc<std::sync::atomic::AtomicU32>, args| {
            Box::pin(async move {
                deps.fetch_add(1, Ordering::SeqCst);
                let command = args
                    .get("command")
                    .and_then(|c| c.as_str())
                    .unwrap_or("?")
                    .to_string();
                Ok(format!("output of {command}"))
            })
        },
    )
    // Marked read-only so the fail-safe approval gate (no capability context
    // in these tests) lets it dispatch; the real tool's mutability is not
    // what these tests exercise.
    .read_only()
}

fn nudges_in_last_request(requests: &Arc<Mutex<Vec<CompletionRequest>>>) -> usize {
    let reqs = requests
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    reqs.last().map_or(0, |r| {
        r.messages
            .iter()
            .filter(|m| matches!(m.role, Role::User) && m.text_content().contains(NOTICE_MARK))
            .count()
    })
}

#[tokio::test]
async fn reading_through_bash_counts_toward_the_gathering_notice() {
    use std::sync::atomic::AtomicU32;

    // The observed failure: ~30 `cat`/`grep`/`ls` calls through `bash` and
    // the notice never came, because only read/search TOOLS were counted.
    // Inspection commands through the shell must count the same.
    let turns: Vec<Vec<StreamEvent>> = (0..GATHERING_NOTICE_AT)
        .map(|i| bash_turn(&format!("call-{i}"), &format!("cat f{i}.rs")))
        .collect();
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let agent = Arc::new(
        Runner::<Arc<AtomicU32>, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(echo_bash_tool())
            .max_iterations(50)
            .build()
            .expect("test agent has a model"),
    );
    let (mut rx, handle) = agent.run_stream(Arc::new(AtomicU32::new(0)), "go", vec![]);
    while rx.recv().await.is_some() {}
    let _ = handle.await;

    assert_eq!(nudges_in_last_request(&requests), 1);
}

#[tokio::test]
async fn running_things_through_bash_does_not_count_as_gathering() {
    use std::sync::atomic::AtomicU32;

    // The same volume of `cargo test`-style calls is real work, not
    // re-gathering: no notice.
    let turns: Vec<Vec<StreamEvent>> = (0..GATHERING_NOTICE_AT)
        .map(|i| bash_turn(&format!("call-{i}"), &format!("cargo test -p crate{i}")))
        .collect();
    let model = ScriptedModel::new(turns);
    let requests = model.requests.clone();

    let agent = Arc::new(
        Runner::<Arc<AtomicU32>, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(echo_bash_tool())
            .max_iterations(50)
            .build()
            .expect("test agent has a model"),
    );
    let (mut rx, handle) = agent.run_stream(Arc::new(AtomicU32::new(0)), "go", vec![]);
    while rx.recv().await.is_some() {}
    let _ = handle.await;

    assert_eq!(nudges_in_last_request(&requests), 0);
}

#[tokio::test]
async fn argument_whitespace_does_not_evade_the_repeat_guard() {
    use std::sync::atomic::{AtomicU32, Ordering};

    // The same `cat Cargo.toml` emitted with different JSON whitespace each
    // time. Keyed on the raw text these were four distinct signatures and the
    // command ran four times; keyed on the parsed value they are one call.
    let variants = [
        r#"{"command":"cat Cargo.toml"}"#,
        r#"{ "command": "cat Cargo.toml" }"#,
        r#"{"command" : "cat Cargo.toml"}"#,
        "{\n  \"command\": \"cat Cargo.toml\"\n}",
    ];
    let turns: Vec<Vec<StreamEvent>> = variants
        .iter()
        .enumerate()
        .map(|(i, args)| {
            vec![
                StreamEvent::ToolCallStart {
                    id: format!("call-{i}"),
                    name: "bash".into(),
                },
                StreamEvent::ToolCallArgsDelta {
                    id: format!("call-{i}"),
                    fragment: (*args).to_string(),
                },
                StreamEvent::ToolCallEnd {
                    id: format!("call-{i}"),
                },
                StreamEvent::Done {
                    usage: Usage::default(),
                    stop: Some(StopReason::ToolUse),
                },
            ]
        })
        .collect();
    let model = ScriptedModel::new(turns);

    let calls = Arc::new(AtomicU32::new(0));
    let agent = Arc::new(
        Runner::<Arc<AtomicU32>, String>::builder()
            .model_arc(Arc::new(model))
            .system_prompt("sys")
            .tool(echo_bash_tool())
            .max_iterations(20)
            .build()
            .expect("test agent has a model"),
    );
    let (mut rx, handle) = agent.run_stream(calls.clone(), "go", vec![]);
    let mut refused = 0;
    while let Some(event) = rx.recv().await {
        if let RunEvent::ToolEnd { result, .. } = event {
            if result.contains("repeated call:") {
                refused += 1;
            }
        }
    }
    let _ = handle.await;

    assert_eq!(
        calls.load(Ordering::SeqCst),
        REPEATED_TOOL_CALL_LIMIT - 1,
        "the command must execute once regardless of argument whitespace"
    );
    assert!(
        refused >= 1,
        "later whitespace variants must be refused as repeats"
    );
}

/// A call's `ToolStart` carries the label its tool declares (design spec
/// §9.6), and a call of a tool that does not exist its name made readable:
/// every frontend shows this, never the raw id.
#[tokio::test]
async fn a_tool_start_carries_the_label_its_tool_declares() {
    fn call(id: &str, name: &str, args: &str) -> [StreamEvent; 3] {
        [
            StreamEvent::ToolCallStart {
                id: id.into(),
                name: name.into(),
            },
            StreamEvent::ToolCallArgsDelta {
                id: id.into(),
                fragment: args.into(),
            },
            StreamEvent::ToolCallEnd { id: id.into() },
        ]
    }
    let mut first: Vec<StreamEvent> = call("c0", "map_folder", "{\"path\":\".\"}").into();
    first.extend(call("c1", "frob_nicate", "{}"));
    first.push(StreamEvent::Done {
        usage: Usage::default(),
        stop: Some(StopReason::ToolUse),
    });
    let turns = vec![
        first,
        vec![
            StreamEvent::TextDelta("done".into()),
            StreamEvent::Done {
                usage: Usage::default(),
                stop: Some(StopReason::EndTurn),
            },
        ],
    ];
    let map = Tool::from_def(
        ToolDef::new(
            "map_folder",
            "test tool",
            serde_json::json!({"type": "object", "properties": {"path": {"type": "string"}}}),
        )
        .with_display(model::ToolDisplay::new(
            "Map",
            model::ToolTarget::Folder("path"),
        )),
        |(): (), _args| Box::pin(async move { Ok("{}".to_string()) }),
    )
    .read_only();
    let agent = Arc::new(
        Runner::<(), String>::builder()
            .model_arc(Arc::new(ScriptedModel::new(turns)))
            .system_prompt("sys")
            .tool(map)
            .max_iterations(5)
            .build()
            .expect("test agent has a model"),
    );

    let (mut rx, handle) = agent.run_stream((), "go", vec![]);
    let mut labels = Vec::new();
    while let Some(event) = rx.recv().await {
        if let RunEvent::ToolStart { label, .. } = event {
            labels.push(label.text());
        }
    }
    let _ = handle.await;
    assert_eq!(labels, ["Map workspace", "Frob nicate"]);
}

/// A call the model starts writing is named at once, before its arguments
/// are whole: one `ToolCalling` per call, a start repeated across chunks
/// included, each before any `ToolStart`. Its verb is the one its tool
/// declares, and none for an MCP tool or a tool that does not exist.
#[tokio::test]
async fn a_call_is_named_while_its_arguments_stream() {
    fn start(id: &str, name: &str) -> StreamEvent {
        StreamEvent::ToolCallStart {
            id: id.into(),
            name: name.into(),
        }
    }
    fn args(id: &str, fragment: &str) -> StreamEvent {
        StreamEvent::ToolCallArgsDelta {
            id: id.into(),
            fragment: fragment.into(),
        }
    }
    let first = vec![
        start("c0", "map_folder"),
        args("c0", "{\"path\""),
        // The name lands in a second chunk too (M4): still one call.
        start("c0", "map_folder"),
        args("c0", ":\".\"}"),
        StreamEvent::ToolCallEnd { id: "c0".into() },
        start("c1", "search_issues"),
        args("c1", "{}"),
        StreamEvent::ToolCallEnd { id: "c1".into() },
        start("c2", "frob_nicate"),
        args("c2", "{}"),
        StreamEvent::ToolCallEnd { id: "c2".into() },
        StreamEvent::Done {
            usage: Usage::default(),
            stop: Some(StopReason::ToolUse),
        },
    ];
    let turns = vec![first, text_turn("done")];
    let tool = |name: &'static str, display: model::ToolDisplay| {
        Tool::from_def(
            ToolDef::new(
                name,
                "test tool",
                serde_json::json!({"type": "object", "properties": {"path": {"type": "string"}}}),
            )
            .with_display(display),
            |(): (), _args| Box::pin(async move { Ok("{}".to_string()) }),
        )
        .read_only()
    };
    let agent = Arc::new(
        Runner::<(), String>::builder()
            .model_arc(Arc::new(ScriptedModel::new(turns)))
            .system_prompt("sys")
            .tool(tool(
                "map_folder",
                model::ToolDisplay::new("Map", model::ToolTarget::Folder("path")),
            ))
            .tool(tool(
                "search_issues",
                model::ToolDisplay::remote("github", "search_issues"),
            ))
            .max_iterations(5)
            .build()
            .expect("test agent has a model"),
    );

    let (mut rx, handle) = agent.run_stream((), "go", vec![]);
    let mut seen = Vec::new();
    while let Some(event) = rx.recv().await {
        match event {
            RunEvent::ToolCalling { verb } => seen.push(format!("calling {verb:?}")),
            RunEvent::ToolStart { call_id, .. } => seen.push(format!("start {call_id}")),
            _ => {}
        }
    }
    let _ = handle.await;
    assert_eq!(
        seen,
        [
            "calling Some(\"Map\")",
            "calling None",
            "calling None",
            "start c0",
            "start c1",
            "start c2",
        ]
    );
}

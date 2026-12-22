//! Where each agent event goes in a one-shot run: steps, tool results and the status.

use super::*;

/// One-shot shows no steps (they are the TUI's and the editor's): a tool
/// call's raw id reaches neither stdout, which a script takes as the
/// answer, nor stderr; the steps' words stay off both too.
#[tokio::test]
async fn one_shot_never_prints_a_tool_id_or_a_step() {
    let (op_tx, _op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    let calls = [
        ("repo_map", serde_json::json!({ "path": "." })),
        ("detect_languages", serde_json::json!({})),
    ];
    for (at, (name, args)) in calls.iter().enumerate() {
        let call_id = format!("call_{at}");
        event_tx
            .send(AgentEvent::ToolStart {
                label: registration::label_of(name, args),
                name: (*name).to_string(),
                args: args.clone(),
                call_id: call_id.clone(),
            })
            .await
            .unwrap();
        event_tx
            .send(AgentEvent::ToolEnd {
                call_id,
                result: r#"{"code":"ok","summary":"done"}"#.to_string(),
                held: None,
            })
            .await
            .unwrap();
    }
    for event in [
        AgentEvent::TextDelta {
            data: "A Rust workspace.".to_string(),
        },
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::TurnIdle,
    ] {
        event_tx.send(event).await.unwrap();
    }
    let (mut out, mut err) = (Vec::new(), Vec::new());
    run_one_shot_to(
        &op_tx,
        &mut event_rx,
        String::new(),
        "what is this?".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect("the turn finishes");
    assert_eq!(String::from_utf8(out).unwrap(), "A Rust workspace.\n");
    let err = String::from_utf8(err).unwrap();
    for word in ["repo_map", "detect_languages", "Map", "Detect"] {
        assert!(!err.contains(word), "{word}: {err:?}");
    }
}

/// A clamped `bash` result (`truncated`, its output cut to a head and a
/// tail) is a step like any other: stdout carries only the answer, and
/// stderr none of the step's words, as for a whole result.
#[tokio::test]
async fn one_shot_shows_a_clamped_bash_result_as_no_step() {
    let (op_tx, _op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(16);
    let args = serde_json::json!({ "command": "seq 1 6000" });
    event_tx
        .send(AgentEvent::ToolStart {
            label: registration::label_of("bash", &args),
            name: "bash".to_string(),
            args,
            call_id: "call_0".to_string(),
        })
        .await
        .unwrap();
    event_tx
        .send(AgentEvent::ToolEnd {
            call_id: "call_0".to_string(),
            result: r#"{"code":"truncated","summary":"exit=0: 1","data":{"exit":0,"output":"1\n…[9000 chars omitted]…\n6000","truncated":true,"total_bytes":25000}}"#
                .to_string(),
            held: None,
        })
        .await
        .unwrap();
    for event in [
        AgentEvent::TextDelta {
            data: "The count ends at 6000.".to_string(),
        },
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::TurnIdle,
    ] {
        event_tx.send(event).await.unwrap();
    }
    let (mut out, mut err) = (Vec::new(), Vec::new());
    run_one_shot_to(
        &op_tx,
        &mut event_rx,
        String::new(),
        "count to 6000".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect("the turn finishes");
    assert_eq!(String::from_utf8(out).unwrap(), "The count ends at 6000.\n");
    let err = String::from_utf8(err).unwrap();
    for word in ["bash", "Run", "omitted"] {
        assert!(!err.contains(word), "{word}: {err:?}");
    }
}

/// The reply and its call: text, thinking, a step from its start to its end,
/// and a rejected draft.
fn reply_events() -> Vec<AgentEvent> {
    vec![
        AgentEvent::TextDelta {
            data: "Answer.".to_string(),
        },
        AgentEvent::ThinkingDelta {
            data: "hmm".to_string(),
        },
        AgentEvent::ToolStart {
            name: "read".to_string(),
            label: registration::label_of("read", &serde_json::json!({})),
            args: serde_json::json!({}),
            call_id: "c1".to_string(),
        },
        AgentEvent::ToolArgsRewritten {
            call_id: "c1".to_string(),
            label: registration::label_of("read", &serde_json::json!({"path": "b"})),
            args: serde_json::json!({"path": "b"}),
        },
        AgentEvent::HookRunning {
            label: Some("Checking the call".to_string()),
        },
        AgentEvent::ToolCalling {
            verb: Some("Read".to_string()),
        },
        AgentEvent::StreamQuiet {
            quiet_ms: Some(12_000),
        },
        AgentEvent::ToolProgress {
            call_id: "c1".to_string(),
            chunk: "a line the command printed\n".to_string(),
            spent: false,
        },
        AgentEvent::ToolEnd {
            call_id: "c1".to_string(),
            result: "{}".to_string(),
            held: None,
        },
        AgentEvent::DraftRejected {
            capability: "grounding".to_string(),
            reason: "unsupported".to_string(),
            draft_solid_bytes: None,
        },
    ]
}

/// A request to the model, its usage, and an idle with no `Done` before it.
fn request_events() -> Vec<AgentEvent> {
    vec![
        AgentEvent::RequestStart {
            n: 1,
            model: "m".to_string(),
            sent: std::sync::Arc::new(agent::sent::RequestSent::of_system("sys")),
        },
        AgentEvent::RequestEnd {
            n: 1,
            ending: agent::RequestEnding::Answered,
            usage: agent::model::Usage::default(),
            cache_reported: true,
            usage_reported: false,
            first_token_ms: Some(5),
            stop: None,
            broke: None,
            watch: None,
        },
        AgentEvent::UsageUpdate {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::TurnIdle,
    ]
}

/// The shared notices: a compaction and the cuts.
fn notice_events() -> Vec<AgentEvent> {
    vec![
        AgentEvent::Compacted {
            before: 4,
            after: 2,
            in_turn: false,
            summary: None,
        },
        AgentEvent::Compacting,
        AgentEvent::PromptCut {
            expected: 9,
            reported: 4,
        },
        AgentEvent::ThinkingCut {
            thought: 2_500,
            limit: 2_000,
            recovery: agent::ThinkingRecovery::ReasoningOff,
        },
        AgentEvent::ThinkingRepeat {
            thought: 1_200,
            looped: 300,
            recovery: agent::ThinkingRecovery::ReasoningOff,
        },
        AgentEvent::RepeatCut {
            dropped: 600,
            bytes: 2_400,
        },
    ]
}

/// The session: its context, its commands, a save, a setting and a clear.
fn session_events() -> Vec<AgentEvent> {
    vec![
        AgentEvent::ContextUsage {
            used_tokens: 1,
            window_tokens: 2,
            split: agent::ContextSplit::default(),
        },
        AgentEvent::SlashCommandsUpdated {
            commands: Vec::new(),
        },
        AgentEvent::SessionSaved {
            session_id: "s".to_string(),
        },
        AgentEvent::SessionSettingChanged {
            session_id: "s".to_string(),
            name: "effort".to_string(),
            value: "high".to_string(),
            was: None,
        },
        AgentEvent::SessionCleared,
    ]
}

/// The run's own housekeeping: a nudge, shed results, the model and the tools
/// changed, a file written.
fn housekeeping_events() -> Vec<AgentEvent> {
    vec![
        AgentEvent::Nudged {
            kind: agent::NudgeKind::EmptyReply,
            text: Some("Your last reply was empty.".into()),
            calls: Vec::new(),
        },
        AgentEvent::Shed {
            n: 2,
            results: 1,
            tokens: 100,
            calls: Vec::new(),
        },
        AgentEvent::ModelChanged {
            was: None,
            is: None,
        },
        AgentEvent::ToolsChanged {
            added: vec!["bash".into()],
            removed: Vec::new(),
            changed: Vec::new(),
        },
        AgentEvent::WorkingSetChanged {
            session_id: "s".to_string(),
            change: agent::capabilities_core::ChangeEvent {
                path: "a.rs".to_string(),
                file: None,
            },
        },
    ]
}

/// The end: an approval, text after it, an incomplete turn, `Done` and an
/// error.
fn ending_events() -> Vec<AgentEvent> {
    vec![
        AgentEvent::ApprovalRequest {
            approval_id: 7,
            tool_name: "bash".to_string(),
            label: agent::capabilities_core::tool_label("bash", &serde_json::json!({})),
            args: serde_json::json!({}),
            call_id: "c2".to_string(),
            session_rule: None,
            findings: Vec::new(),
        },
        AgentEvent::TextDelta {
            data: "Final.".to_string(),
        },
        AgentEvent::TurnIncomplete {
            ending: agent::TurnIncomplete {
                reason: agent::IncompleteReason::Stalled,
                promised: String::new(),
                recovery_spent: false,
            },
        },
        AgentEvent::Done {
            input_tokens: 1,
            output_tokens: 1,
        },
        AgentEvent::Error {
            message: "boom".to_string(),
            source: AgentErrorSource::Run,
        },
    ]
}

/// The name of `event`'s variant. The match names every variant, so a new one
/// fails to compile here until it has its place in the one-shot test.
fn variant_name(event: &AgentEvent) -> &'static str {
    match event {
        AgentEvent::TextDelta { .. } => "TextDelta",
        AgentEvent::ThinkingDelta { .. } => "ThinkingDelta",
        AgentEvent::ToolStart { .. } => "ToolStart",
        AgentEvent::ToolArgsRewritten { .. } => "ToolArgsRewritten",
        AgentEvent::ToolCalling { .. } => "ToolCalling",
        AgentEvent::HookRunning { .. } => "HookRunning",
        AgentEvent::StreamQuiet { .. } => "StreamQuiet",
        AgentEvent::ToolProgress { .. } => "ToolProgress",
        AgentEvent::ToolEnd { .. } => "ToolEnd",
        AgentEvent::DraftRejected { .. } => "DraftRejected",
        AgentEvent::TurnIncomplete { .. } => "TurnIncomplete",
        AgentEvent::RequestStart { .. } => "RequestStart",
        AgentEvent::RequestEnd { .. } => "RequestEnd",
        AgentEvent::UsageUpdate { .. } => "UsageUpdate",
        AgentEvent::Done { .. } => "Done",
        AgentEvent::TurnIdle => "TurnIdle",
        AgentEvent::Error { .. } => "Error",
        AgentEvent::Compacted { .. } => "Compacted",
        AgentEvent::Compacting => "Compacting",
        AgentEvent::PromptCut { .. } => "PromptCut",
        AgentEvent::ThinkingCut { .. } => "ThinkingCut",
        AgentEvent::ThinkingRepeat { .. } => "ThinkingRepeat",
        AgentEvent::RepeatCut { .. } => "RepeatCut",
        AgentEvent::ContextUsage { .. } => "ContextUsage",
        AgentEvent::SlashCommandsUpdated { .. } => "SlashCommandsUpdated",
        AgentEvent::SessionSaved { .. } => "SessionSaved",
        AgentEvent::SessionSettingChanged { .. } => "SessionSettingChanged",
        AgentEvent::SessionSettingKept { .. } => "SessionSettingKept",
        AgentEvent::SessionReset { .. } => "SessionReset",
        AgentEvent::SessionCleared => "SessionCleared",
        AgentEvent::WorkingSetChanged { .. } => "WorkingSetChanged",
        AgentEvent::ApprovalRequest { .. } => "ApprovalRequest",
        AgentEvent::Nudged { .. } => "Nudged",
        AgentEvent::Shed { .. } => "Shed",
        AgentEvent::ModelChanged { .. } => "ModelChanged",
        AgentEvent::ToolsChanged { .. } => "ToolsChanged",
    }
}

/// Every event variant goes through the one-shot drain without a panic.
/// The drain names every variant, so a new one fails to compile there
/// until it has a place; `variant_name` lists them all once. Only the
/// answer reaches stdout, and an approval is denied.
#[tokio::test]
async fn every_event_variant_has_its_place_in_one_shot() {
    let events = [
        reply_events(),
        request_events(),
        notice_events(),
        session_events(),
        housekeeping_events(),
        ending_events(),
    ]
    .concat();
    let mut names: Vec<&str> = events.iter().map(variant_name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), 34, "one of each variant");

    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (event_tx, mut event_rx) = mpsc::channel(events.len());
    for event in events {
        event_tx.send(event).await.unwrap();
    }
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let outcome = run_one_shot_to(
        &op_tx,
        &mut event_rx,
        "s".to_string(),
        "hello".to_string(),
        &mut out,
        &mut err,
    )
    .await;
    assert_eq!(
        outcome.expect_err("the error ends it").to_string(),
        "The turn failed: boom"
    );
    assert!(matches!(op_rx.recv().await, Some(AgentOp::Chat { .. })));
    assert!(matches!(
        op_rx.recv().await,
        Some(AgentOp::ApprovalResponse { approval_id: 7, .. })
    ));
    let stdout = String::from_utf8(out).unwrap();
    assert!(
        stdout.contains("Answer."),
        "the answer reaches stdout: {stdout:?}"
    );
    assert!(
        !stdout.contains("hmm")
            && !stdout.contains("Final.")
            && !stdout.contains("the command printed"),
        "{stdout:?}"
    );
    // The bytes of both streams, whole.
    assert_eq!(stdout, "Answer.\n");
    assert_eq!(
        String::from_utf8(err).unwrap(),
        concat!(
        "↻ grounding rejected this draft: unsupported\n",
        "→ Compacting the conversation to make room\n",
        "→ The server read 4 of 9 tokens and dropped the rest; old tool output was shed to fit\n",
        "→ The model thought for 2.5k tokens, past its 2k limit; turned thinking off for the rest of this turn\n",
        "→ The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the loop; asked again without thinking\n",
        "→ The reply began to repeat itself; it was stopped and about 600 tokens of the loop dropped\n",
        )
    );
}

/// One-shot `/status` prints the shared report, the model's engine and
/// limits in the words `/model` and ACP's `/settings` use, and runs no
/// turn.
#[tokio::test]
async fn one_shot_status_prints_the_engine_and_limits() {
    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (_event_tx, mut event_rx) = mpsc::channel(4);
    let cfg = agent::config::Config::default();
    let gpt: agent::model::ModelRef = "openai:gpt-4o".parse().unwrap();
    let agent = tokio::spawn({
        let cfg = cfg.clone();
        let gpt = gpt.clone();
        async move {
            let Some(AgentOp::StatusSnapshot { reply, .. }) = op_rx.recv().await else {
                panic!("a status snapshot, not a turn");
            };
            let report =
                agent::status_report::status_report(&cfg, Some(&gpt), 0, Vec::new(), None, &[])
                    .await;
            let _ = reply.send(report);
            op_rx.recv().await.is_none()
        }
    });
    let (mut out, mut err) = (Vec::new(), Vec::new());
    run_one_shot_to(
        &op_tx,
        &mut event_rx,
        "s-1".to_string(),
        "/status".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect("the status prints");
    drop(op_tx);
    assert!(agent.await.unwrap(), "no turn after the status");
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("## Limits"), "{out}");
    for field in ["Reply room", "Thinking allowance", "Tool result cap"] {
        assert!(out.contains(&format!("| {field} |")), "{field} in {out}");
    }
    let facts = agent::model_facts::ModelFacts::for_model(&gpt, &cfg);
    for row in agent::present::model_fact_rows(&facts) {
        assert!(
            out.contains(&format!("| {} | {} |", row.field, row.value)),
            "{} in {out}",
            row.field
        );
    }
    assert!(err.is_empty());
}

/// One-shot `/status` prints the `changed files` row the io capability
/// contributes, counting what the session's tools wrote.
#[tokio::test]
async fn one_shot_status_counts_the_files_the_session_wrote() {
    use agent::capabilities_core::{Capability, CapabilityContext};

    let workspace = tempfile::tempdir().unwrap();
    let io = capability_io::LocalIo::with_workspace(vec![workspace.path().to_path_buf()]).unwrap();
    let ctx = CapabilityContext::detached();
    let tools = io.tools();
    let write = tools.iter().find(|tool| tool.def.name == "write").unwrap();
    (write.handler)(
        ctx.clone(),
        serde_json::json!({"path": "note.txt", "content": "x\n"}),
    )
    .await
    .unwrap();

    let (op_tx, mut op_rx) = mpsc::channel(4);
    let (_event_tx, mut event_rx) = mpsc::channel(4);
    let cfg = agent::config::Config::default();
    let agent = tokio::spawn(async move {
        let Some(AgentOp::StatusSnapshot { reply, .. }) = op_rx.recv().await else {
            panic!("a status snapshot, not a turn");
        };
        let report =
            agent::status_report::status_report(&cfg, None, 1, io.status_rows(&ctx), None, &[])
                .await;
        let _ = reply.send(report);
    });
    let (mut out, mut err) = (Vec::new(), Vec::new());
    run_one_shot_to(
        &op_tx,
        &mut event_rx,
        "s-1".to_string(),
        "/status".to_string(),
        &mut out,
        &mut err,
    )
    .await
    .expect("the status prints");
    agent.await.unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(out.contains("| changed files | 1 (1 added) |"), "{out}");
    assert!(err.is_empty());
}

//! One of each event, applied to a turn in a stated state: what it answers,
//! the blocks it leaves pending, the phase it leaves and the trace's nodes.
//! [`kind`] matches every variant with no wildcard, so an event added to
//! [`AgentEvent`] does not compile until it has a line here.
use std::fmt::Write as _;

use super::support::{
    ask_bash, done, draft_rejected, end_ok, request_end, request_start, start_bash, text_delta,
    thinking, Held,
};
use crate::turn::Applied;
use crate::{AgentErrorSource, AgentEvent};

/// The variant's name.
fn kind(event: &AgentEvent) -> &'static str {
    match event {
        AgentEvent::TextDelta { .. } => "TextDelta",
        AgentEvent::ThinkingDelta { .. } => "ThinkingDelta",
        AgentEvent::ToolStart { .. } => "ToolStart",
        AgentEvent::ToolArgsRewritten { .. } => "ToolArgsRewritten",
        AgentEvent::ToolCalling { .. } => "ToolCalling",
        AgentEvent::StreamQuiet { .. } => "StreamQuiet",
        AgentEvent::HookRunning { .. } => "HookRunning",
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
        AgentEvent::Compacting => "Compacting",
        AgentEvent::Compacted { .. } => "Compacted",
        AgentEvent::Nudged { .. } => "Nudged",
        AgentEvent::Shed { .. } => "Shed",
        AgentEvent::ModelChanged { .. } => "ModelChanged",
        AgentEvent::ToolsChanged { .. } => "ToolsChanged",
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
    }
}

/// How many variants [`kind`] names.
const KINDS: usize = 36;

/// One event of each kind, in the order [`kind`] names them.
fn one_of_each() -> Vec<AgentEvent> {
    let mut events = streamed();
    events.extend(told());
    events
}

/// The events of a request's stream and its calls, `TextDelta` to `Error`.
fn streamed() -> Vec<AgentEvent> {
    let args = serde_json::json!({ "command": "echo bye" });
    vec![
        text_delta("Hello."),
        thinking("Hmm."),
        start_bash("c"),
        AgentEvent::ToolArgsRewritten {
            call_id: "b".to_string(),
            label: capabilities_core::tool_label("bash", &args),
            args: args.clone(),
        },
        AgentEvent::ToolCalling {
            verb: Some("Run".to_string()),
        },
        AgentEvent::StreamQuiet {
            quiet_ms: Some(3_000),
        },
        AgentEvent::HookRunning {
            label: Some("grounding".to_string()),
        },
        AgentEvent::ToolProgress {
            call_id: "b".to_string(),
            chunk: "hi\n".to_string(),
            spent: false,
        },
        end_ok("b"),
        draft_rejected(),
        AgentEvent::TurnIncomplete {
            ending: crate::TurnIncomplete {
                reason: crate::IncompleteReason::Truncated,
                promised: "NAME".to_string(),
                recovery_spent: false,
            },
        },
        request_start(2),
        request_end(1, 100, 5, 20, 12),
        AgentEvent::UsageUpdate {
            input_tokens: 10,
            output_tokens: 20,
        },
        done(),
        AgentEvent::TurnIdle,
        AgentEvent::Error {
            source: AgentErrorSource::Run,
            message: "the server went away".to_string(),
        },
    ]
}

/// The events that tell of the run, the session and the context,
/// `Compacting` to `ApprovalRequest`.
fn told() -> Vec<AgentEvent> {
    let model = |id: &str| format!("omlx:{id}").parse().ok();
    vec![
        AgentEvent::Compacting,
        AgentEvent::Compacted {
            before: 40,
            after: 6,
            in_turn: true,
            summary: None,
        },
        AgentEvent::Nudged {
            kind: crate::NudgeKind::Announced,
            text: Some("Make the call now.".to_string()),
            calls: Vec::new(),
        },
        AgentEvent::Shed {
            n: 2,
            results: 2,
            tokens: 900,
            calls: vec!["Read src/a.rs".to_string()],
        },
        AgentEvent::ModelChanged {
            was: model("a"),
            is: model("b"),
        },
        AgentEvent::ToolsChanged {
            added: vec!["read".to_string()],
            removed: vec!["web_search".to_string()],
            changed: Vec::new(),
        },
        AgentEvent::PromptCut {
            expected: 9_000,
            reported: 4_000,
        },
        AgentEvent::ThinkingCut {
            thought: 2_500,
            limit: 2_000,
            recovery: crate::ThinkingRecovery::ReasoningOff,
        },
        AgentEvent::ThinkingRepeat {
            thought: 1_200,
            looped: 300,
            recovery: crate::ThinkingRecovery::ReasoningOff,
        },
        AgentEvent::RepeatCut {
            dropped: 4,
            bytes: 4,
        },
        AgentEvent::ContextUsage {
            used_tokens: 1,
            window_tokens: 2,
            split: crate::ContextSplit::default(),
        },
        AgentEvent::SlashCommandsUpdated {
            commands: vec![capabilities_core::SlashCommandSpec::new(
                "hello",
                "Say hello",
            )],
        },
        AgentEvent::SessionSaved {
            session_id: "s".to_string(),
        },
        AgentEvent::SessionSettingChanged {
            session_id: "s".to_string(),
            name: "mode".to_string(),
            value: "auto".to_string(),
            was: Some("manual".to_string()),
        },
        AgentEvent::SessionSettingKept {
            session_id: "s".to_string(),
            name: "mode".to_string(),
            value: "auto".to_string(),
            provider: None,
        },
        AgentEvent::SessionReset {
            session_id: "s".to_string(),
        },
        AgentEvent::SessionCleared,
        AgentEvent::WorkingSetChanged {
            session_id: "s".to_string(),
            change: capabilities_core::ChangeEvent {
                path: "src/a.rs".to_string(),
                file: None,
            },
        },
        ask_bash("c"),
    ]
}

/// A turn on the held clock: begun, its first request sent and answering
/// in text, `b` running.
fn stated() -> Held {
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(1, &request_start(1));
    held.on(2, &text_delta("Running it.\n"));
    held.on(3, &start_bash("b"));
    held
}

/// What `applied` says, its instant as milliseconds after the clock's start.
fn said(held: &Held, applied: &Applied) -> String {
    let phase = applied.phase.as_ref().map(|(phase, at)| {
        let ms = at.saturating_duration_since(held.at(0)).as_millis();
        format!("{} at {ms}", phase.label())
    });
    format!(
        "reprint {} started {:?} finished {} redo {:?} phase {phase:?} out_tokens {:?}",
        applied.reprint, applied.started, applied.finished, applied.redo, applied.out_tokens
    )
}

#[test]
fn one_of_each_event_answers_as_stated() {
    let events = one_of_each();
    let kinds: std::collections::BTreeSet<&str> = events.iter().map(kind).collect();
    assert_eq!(kinds.len(), KINDS, "one event of each kind, none twice");
    let mut text = String::new();
    for event in &events {
        let mut held = stated();
        let at = held.at(10);
        let applied = held.transcript.apply_at(event, at);
        let nodes: usize = held
            .trace(20)
            .turns
            .iter()
            .map(|turn| turn.nodes.len())
            .sum();
        let _ = writeln!(
            text,
            "{}: {}\n  pending {:?}\n  phase {} nodes {nodes}",
            kind(event),
            said(&held, &applied),
            held.transcript.pending_blocks,
            held.transcript.live.phase.label(),
        );
    }
    assert_eq!(text, EACH_EVENT);
}

const EACH_EVENT: &str = r#"TextDelta: reprint false started None finished false redo None phase Some("Writing at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Writing nodes 6
ThinkingDelta: reprint false started None finished false redo None phase Some("Thinking at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Thinking nodes 6
ToolStart: reprint false started Some("c") finished false redo None phase Some("Running at 3") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 6
ToolArgsRewritten: reprint false started None finished false redo None phase Some("Running at 3") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 5
ToolCalling: reprint false started None finished false redo None phase Some("Calling at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }, ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Running, result: None, progress: Progress { text: "", spent: false }, elapsed_ms: None }]
  phase Calling nodes 5
StreamQuiet: reprint false started None finished false redo None phase Some("Calling at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Calling nodes 5
HookRunning: reprint false started None finished false redo None phase Some("grounding at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase grounding nodes 6
ToolProgress: reprint false started None finished false redo None phase Some("Running at 3") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 5
ToolEnd: reprint false started None finished false redo None phase Some("Reading at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }, ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Done, result: Some("{\"code\":\"ok\",\"data\":{\"content\":\"a\\nb\\n\"}}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(7) }]
  phase Reading nodes 5
DraftRejected: reprint false started None finished false redo None phase Some("Reading at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }, ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Running, result: None, progress: Progress { text: "", spent: false }, elapsed_ms: None }, RejectedDraft { text: "", capability: "grounding", reason: "unsupported claim\nquote the search", continues: false }]
  phase Reading nodes 6
TurnIncomplete: reprint false started None finished false redo Some(Some(Resume)) phase Some("Working at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }, ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Error, result: Some("{\"code\":\"error\",\"error\":\"Ended without a result\"}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(7) }, Incomplete { ending: TurnIncomplete { reason: Truncated, promised: "NAME", recovery_spent: false } }]
  phase Working nodes 5
RequestStart: reprint false started None finished false redo None phase Some("Running at 3") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 6
RequestEnd: reprint false started None finished false redo None phase Some("Running at 3") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 5
UsageUpdate: reprint false started None finished false redo None phase Some("Running at 3") out_tokens Some(20)
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 5
Done: reprint false started None finished false redo None phase Some("Working at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }, ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Error, result: Some("{\"code\":\"error\",\"error\":\"Ended without a result\"}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(7) }, Stats { in_tok: 1, out_tok: 1, elapsed_ms: 10, work: Tally { steps: 1, added: 0, removed: 0 } }]
  phase Working nodes 5
TurnIdle: reprint false started None finished true redo None phase Some("Working at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }, ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Error, result: Some("{\"code\":\"error\",\"error\":\"Stopped before it finished\"}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(7) }]
  phase Working nodes 6
Error: reprint false started None finished true redo Some(Some(TryAgain)) phase Some("Working at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }, ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Error, result: Some("{\"code\":\"error\",\"error\":\"Stopped before it finished\"}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(7) }, Failed { failure: Run, message: "the server went away" }]
  phase Working nodes 6
Compacting: reprint false started None finished false redo None phase Some("Compacting at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }, ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Running, result: None, progress: Progress { text: "", spent: false }, elapsed_ms: None }, System { text: "Compacting the conversation to make room" }]
  phase Compacting nodes 6
Compacted: reprint false started None finished false redo None phase Some("Reading at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }, ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Running, result: None, progress: Progress { text: "", spent: false }, elapsed_ms: None }, System { text: "Compacted 40 messages → 6" }]
  phase Reading nodes 6
Nudged: reprint false started None finished false redo None phase Some("Running at 3") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 6
Shed: reprint false started None finished false redo None phase Some("Running at 3") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 5
ModelChanged: reprint false started None finished false redo None phase Some("Running at 3") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 6
ToolsChanged: reprint false started None finished false redo None phase Some("Running at 3") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 7
PromptCut: reprint false started None finished false redo None phase Some("Working at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }, ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Running, result: None, progress: Progress { text: "", spent: false }, elapsed_ms: None }, System { text: "The server read 4k of 9k tokens and dropped the rest; old tool output was shed to fit" }]
  phase Working nodes 6
ThinkingCut: reprint false started None finished false redo None phase Some("Reading at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }, ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Running, result: None, progress: Progress { text: "", spent: false }, elapsed_ms: None }, System { text: "The model thought for 2.5k tokens, past its 2k limit; turned thinking off for the rest of this turn" }]
  phase Reading nodes 6
ThinkingRepeat: reprint false started None finished false redo None phase Some("Reading at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }, ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Running, result: None, progress: Progress { text: "", spent: false }, elapsed_ms: None }, System { text: "The model's thinking began to repeat itself after 1.2k tokens, about 300 of them the loop; asked again without thinking" }]
  phase Reading nodes 6
RepeatCut: reprint false started None finished false redo None phase Some("Working at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }, ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Running, result: None, progress: Progress { text: "", spent: false }, elapsed_ms: None }, System { text: "The reply began to repeat itself; it was stopped and about 4 tokens of the loop dropped" }]
  phase Working nodes 6
ContextUsage: reprint false started None finished false redo None phase Some("Working at 10") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Working nodes 5
SlashCommandsUpdated: reprint false started None finished false redo None phase Some("Running at 3") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 5
SessionSaved: reprint false started None finished false redo None phase Some("Running at 3") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 5
SessionSettingChanged: reprint false started None finished false redo None phase Some("Running at 3") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 6
SessionSettingKept: reprint false started None finished false redo None phase Some("Running at 3") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 6
SessionReset: reprint false started None finished false redo None phase Some("Running at 3") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 5
SessionCleared: reprint false started None finished false redo None phase Some("Running at 3") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 5
WorkingSetChanged: reprint false started None finished false redo None phase Some("Running at 3") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 5
ApprovalRequest: reprint false started None finished false redo None phase Some("Running at 3") out_tokens None
  pending [UserBar { text: "go", verb_len: None }, Text { text: "Running it.\n" }]
  phase Running nodes 7
"#;

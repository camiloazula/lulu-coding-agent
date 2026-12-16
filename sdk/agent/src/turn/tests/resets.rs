//! A reset is whole: after `clear`, after `abandon` and after a second
//! `begin`, every field of the transcript ([`Transcript::state_text`]) is
//! the stated one, so a field that moves into a part and is not reset where
//! it was reset before fails here.
use super::support::{
    ask_bash, draft_rejected, end_ok, request_end, request_start, start_bash, start_read,
    text_delta, thinking, Held,
};
use crate::AgentEvent;

/// A turn left in the middle of everything a reset touches: a session and
/// a provider followed, a window run started and one marked, a call
/// running, one announced by its question, a read settled and held, a
/// thought, a rejected draft, a reply and a part streaming.
fn busy() -> Held {
    let mut held = Held::new();
    let provider: model::ProviderName = "omlx".parse().unwrap();
    held.transcript.follow(Some("s"), Some(&provider));
    held.transcript.window_run("w1");
    held.transcript.window_run("w2");
    held.on(
        1,
        &AgentEvent::ToolStart {
            name: "bash".to_string(),
            label: capabilities_core::tool_label("bash", &serde_json::json!({"command": "ls"})),
            args: serde_json::json!({"command": "ls"}),
            call_id: "w1".to_string(),
        },
    );
    held.begin(10, "do it all");
    held.on(11, &request_start(1));
    held.on(12, &thinking("First this."));
    held.on(13, &text_delta("A draft."));
    held.on(14, &draft_rejected());
    held.on(15, &start_read("r", "src/a.rs"));
    held.on(16, &end_ok("r"));
    held.on(17, &start_bash("b"));
    held.on(18, &ask_bash("q"));
    held.on(19, &text_delta("Now this."));
    held
}

#[test]
fn a_clear_leaves_the_stated_state() {
    let mut held = busy();
    held.transcript.clear();
    assert_eq!(held.transcript.state_text(), CLEARED);
}

#[test]
fn an_abandon_leaves_the_stated_state() {
    let mut held = busy();
    let steps = held.transcript.abandon();
    assert_eq!(format!("{steps:?}"), ABANDONED_STEPS);
    assert_eq!(unclocked(&held.transcript.state_text()), ABANDONED);
}

/// `text` with each turn's end as `_`: `abandon` ends the turn on the wall
/// clock, not the held one.
fn unclocked(text: &str) -> String {
    text.lines()
        .map(|line| match line.split_once(" ended ") {
            Some((before, after)) if line.starts_with("marks[") => {
                let rest = after.split_once(' ').map_or("", |(_, rest)| rest);
                format!("{before} ended _ {rest}\n")
            }
            _ => format!("{line}\n"),
        })
        .collect()
}

#[test]
fn a_second_begin_leaves_the_stated_state() {
    let mut held = busy();
    held.on(20, &request_end(1, 10, 2, 0, 5));
    held.begin(30, "again");
    assert_eq!(held.transcript.state_text(), BEGUN_AGAIN);
}

const CLEARED: &str = r#"pending_blocks: []
transcript_cells: 0
active_block: None
running_steps: []
held_steps: []
live.streaming: true
live.began: 10
live.phase: Writing
live.phase_at: 19
live.out_tokens: 0
live.redo: None
live.stopped: None
live.started: ["b"]
live.announced: []
live.settled: []
live.work: Tally { steps: 1, added: 0, removed: 0 }
live.models_own: []
live.thinking_began: -
last_response: ""
copy_continues: false
reply_turn: None
next_id: 0
taken_cap: 18446744073709551615
at: -
dropped: 0
marks: 0
narration_solid: 0
line_counts: 0
node_ids: 21
active_part: None
early: false
session: Some("s")
provider: Some("omlx")
window_runs: []
window_marked: []
restored: []
"#;

const ABANDONED_STEPS: &str = r#"[ToolCall { call_id: "r", name: "read", label: ToolLabel { verb: "Read", target: Path("src/a.rs") }, args: Object {"path": String("src/a.rs")}, status: Done, result: Some("{\"code\":\"ok\",\"data\":{\"content\":\"a\\nb\\n\"}}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(1) }, ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Error, result: Some("{\"code\":\"error\",\"error\":\"Stopped before it finished\"}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(0) }]"#;

const ABANDONED: &str = r#"pending_blocks: []
transcript_cells: 0
active_block: None
running_steps: []
held_steps: []
live.streaming: false
live.began: -
live.phase: Working
live.phase_at: 19
live.out_tokens: 0
live.redo: None
live.stopped: None
live.started: []
live.announced: []
live.settled: []
live.work: Tally { steps: 2, added: 0, removed: 0 }
live.models_own: []
live.thinking_began: -
last_response: "Now this."
copy_continues: true
reply_turn: Some(0)
next_id: 0
taken_cap: 18446744073709551615
at: -
dropped: 0
marks[0]: start 0 message Some("do it all") began 10 ended _ closed_at Some(6) saved false not_kept 0
marks: 1
narration_solid: 0
line_counts: 0
node_ids: 22
active_part: None
early: false
session: Some("s")
provider: Some("omlx")
window_runs: ["w1"]
window_marked: ["w2"]
restored: []
"#;

const BEGUN_AGAIN: &str = r#"pending_blocks: [UserBar { text: "do it all", verb_len: None }, Thinking { text: "First this.", elapsed_ms: Some(1) }, RejectedDraft { text: "A draft.", capability: "grounding", reason: "unsupported claim\nquote the search", continues: false }, ToolCall { call_id: "r", name: "read", label: ToolLabel { verb: "Read", target: Path("src/a.rs") }, args: Object {"path": String("src/a.rs")}, status: Done, result: Some("{\"code\":\"ok\",\"data\":{\"content\":\"a\\nb\\n\"}}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(1) }, UserBar { text: "again", verb_len: None }]
transcript_cells: 0
active_block: None
running_steps: [ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Running, result: None, progress: Progress { text: "", spent: false }, elapsed_ms: None }]
held_steps: []
live.streaming: true
live.began: 30
live.phase: Reading
live.phase_at: 30
live.out_tokens: 0
live.redo: None
live.stopped: None
live.started: []
live.announced: []
live.settled: []
live.work: Tally { steps: 0, added: 0, removed: 0 }
live.models_own: []
live.thinking_began: -
last_response: "Now this."
copy_continues: false
reply_turn: Some(0)
next_id: 0
taken_cap: 18446744073709551615
at: -
dropped: 0
marks[0]: start 0 message Some("do it all") began 10 ended 30 closed_at Some(5) saved false not_kept 0
marks[1]: start 5 message Some("again") began 30 ended - closed_at None saved false not_kept 0
marks: 2
narration_solid: 0
line_counts: 0
node_ids: 25
active_part: None
early: false
session: Some("s")
provider: Some("omlx")
window_runs: ["w1"]
window_marked: ["w2"]
restored: []
"#;

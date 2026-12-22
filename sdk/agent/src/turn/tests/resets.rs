//! A reset is whole: after `clear`, after `abandon`, after the turn's end
//! and after a second `begin`, every field of the transcript
//! ([`Transcript::state_text`]) is the stated one, so a field that moves into a part and is not reset where
//! it was reset before fails here.
use capabilities_core::TraceFile;

use super::support::{
    ask_bash, draft_rejected, end_ok, request_end, request_start, start_bash, start_read,
    text_delta, thinking, Held,
};
use crate::turn::trace::{RecordWriter, Recorded};
use crate::turn::{Started, Transcript, UnfinishedStep, Unstarted};
use crate::AgentEvent;

/// Where [`busy`]'s events come on the held clock: a minute after its start,
/// after any instant of the wall clock a test reads, so a turn that an
/// abandon ends on the wall clock ends before each of them.
const LATER: u64 = 60_000;

/// A turn left in the middle of everything a reset touches: a turn read back
/// from a saved record, a session and a provider followed, a window run
/// started and one marked, what happened before the first turn, a thought,
/// a rejected draft, an edit and a read settled, the edit's lines read, the
/// read held and the rest taken past the cap, the model stopping short (its
/// narration, a way forward, a stop, and the call it left settled), the
/// request's tokens, a call running and renamed by its question, one
/// announced by the frontend before its question, a reply and a thought
/// streaming.
fn busy() -> Held {
    let mut held = Held::new();
    let at = |ms: u64| LATER + ms;
    held.transcript.replayed = std::mem::take(&mut read_back().replayed);
    let provider: model::ProviderName = "omlx".parse().unwrap();
    held.transcript.follow(Some("s"), Some(&provider));
    held.transcript.window_run("w1");
    held.transcript.window_run("w2");
    let ls = serde_json::json!({"command": "ls"});
    held.on(
        at(1),
        &AgentEvent::ToolStart {
            name: "bash".to_string(),
            label: capabilities_core::tool_label("bash", &ls),
            args: ls,
            call_id: "w1".to_string(),
        },
    );
    // What happens before the first turn is kept for it, and the turn takes
    // it when it begins: it is put back once the turn runs, so each reset
    // meets it.
    held.on(at(2), &setting_changed());
    let early = held.transcript.early.take();
    held.begin(at(10), "do it all");
    held.on(at(11), &request_start(1));
    held.on(at(12), &thinking("First this."));
    held.on(at(13), &text_delta("A draft."));
    held.on(at(14), &draft_rejected());
    let [start_edit, end_edit] = edit();
    held.on(at(15), &start_edit);
    held.on(at(16), &end_edit);
    held.on(at(17), &start_read("r", "src/a.rs"));
    held.on(at(18), &end_ok("r"));
    // The frontend takes what settled, two blocks at most, and holds the
    // read while the run may grow; it reads the turns, so the edit's lines
    // are counted.
    held.transcript.set_taken_cap(2);
    let pending = held.transcript.take_pending();
    for block in held.transcript.fold_settle(pending) {
        held.transcript.mark_taken(block);
    }
    let _ = held.transcript.turns();
    held.on(at(19), &start_bash("d"));
    held.on(at(20), &text_delta("I will run it."));
    held.on(
        at(21),
        &AgentEvent::TurnIncomplete {
            ending: crate::TurnIncomplete {
                reason: crate::IncompleteReason::Truncated,
                promised: "NAME".to_string(),
                recovery_spent: false,
            },
        },
    );
    held.on(at(22), &request_start(2));
    held.on(
        at(23),
        &AgentEvent::UsageUpdate {
            input_tokens: 10,
            output_tokens: 7,
        },
    );
    held.on(at(24), &start_bash("b"));
    held.on(at(25), &ask("b", "echo hi there"));
    let echo_bye = serde_json::json!({"command": "echo bye"});
    held.transcript.announce(
        "q",
        Unstarted {
            since: Some(held.at(at(26))),
            ..Unstarted::new(
                "bash".to_string(),
                capabilities_core::tool_label("bash", &echo_bye),
                echo_bye,
            )
        },
    );
    held.on(at(27), &ask_bash("q"));
    held.on(at(28), &text_delta("Now this."));
    held.on(at(29), &thinking("Then this."));
    held.transcript.early = early;
    held
}

/// A reducer that read one turn back from a saved record: it knows where
/// the turn is and how its node ids moved.
fn read_back() -> Transcript {
    let mut ran = Held::new();
    ran.begin(0, "before");
    ran.on(1, &request_start(1));
    ran.on(2, &text_delta("Done before."));
    ran.on(3, &request_end(1, 10, 2, 0, 1));
    ran.on(4, &AgentEvent::TurnIdle);
    let lines = RecordWriter::default().turn_lines(&ran.transcript, 0, "r0");
    let recorded = Recorded::read(&TraceFile { lines, skipped: 0 });
    let mut back = Transcript::new();
    assert!(back.replay_recorded(
        "before".to_string(),
        "Done before.".to_string(),
        "r0",
        &recorded
    ));
    back
}

/// A setting of the followed session changed.
fn setting_changed() -> AgentEvent {
    AgentEvent::SessionSettingChanged {
        session_id: "s".to_string(),
        name: "mode".to_string(),
        value: "auto".to_string(),
        was: Some("manual".to_string()),
    }
}

/// The start and the end of an edit of `src/b.rs` that changed one line and
/// added one.
fn edit() -> [AgentEvent; 2] {
    let args = serde_json::json!({ "path": "src/b.rs" });
    [
        AgentEvent::ToolStart {
            name: "edit".to_string(),
            label: capabilities_core::tool_label("edit", &args),
            args,
            call_id: "e".to_string(),
        },
        AgentEvent::ToolEnd {
            call_id: "e".to_string(),
            result: serde_json::json!({
                "code": "ok",
                "data": { "path": "src/b.rs", "before": "one\ntwo\n", "after": "one\n2\nthree\n" },
            })
            .to_string(),
            held: None,
        },
    ]
}

/// The question about bash call `call_id`, naming it by `command`.
fn ask(call_id: &str, command: &str) -> AgentEvent {
    let args = serde_json::json!({ "command": command });
    AgentEvent::ApprovalRequest {
        approval_id: 8,
        call_id: call_id.to_string(),
        tool_name: "bash".to_string(),
        label: capabilities_core::tool_label("bash", &args),
        args,
        session_rule: None,
        findings: Vec::new(),
    }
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

/// `text` with the turn's end as `_`, in its mark and wherever its record
/// took it: `abandon` ends the turn on the wall clock, not the held one, and
/// every held instant of [`busy`] comes at [`LATER`] or after. The record
/// reads the wall clock apart from the mark, so its ends may be a
/// millisecond on: every end before `LATER` is masked, not only the mark's.
fn unclocked(text: &str) -> String {
    text.lines()
        .map(|line| {
            let masked = match line.split_once(" ended ") {
                Some((before, after)) if line.starts_with("marks[") => {
                    let rest = after.split_once(' ').map_or("", |(_, rest)| rest);
                    format!("{before} ended _ {rest}")
                }
                _ if line.starts_with("marks[") && line.contains("].log: ") => {
                    wall_ends_masked(line)
                }
                _ => line.to_string(),
            };
            masked + "\n"
        })
        .collect()
}

/// `line` with each `ended: Some(ms)` before [`LATER`] as `ended: Some(_)`.
fn wall_ends_masked(line: &str) -> String {
    const END: &str = "ended: Some(";
    let mut masked = String::new();
    let mut rest = line;
    while let Some(at) = rest.find(END) {
        let (head, tail) = rest.split_at(at + END.len());
        masked.push_str(head);
        let digits = tail
            .find(|ch: char| !ch.is_ascii_digit())
            .unwrap_or(tail.len());
        let (ms, after) = tail.split_at(digits);
        let wall = ms.parse::<u64>().is_ok_and(|ms| ms < LATER);
        masked.push_str(if wall { "_" } else { ms });
        rest = after;
    }
    masked.push_str(rest);
    masked
}

#[test]
fn a_turn_end_leaves_the_stated_state() {
    let mut held = busy();
    held.on(LATER + 30, &AgentEvent::TurnIdle);
    assert_eq!(held.transcript.state_text(), ENDED);
}

/// A turn that thinks, with no call to settle: what the end and an abandon
/// do to the thought. (In [`busy`]'s turn, settling the announced call
/// closes the thought first.)
fn thinking_turn() -> Held {
    let mut held = Held::new();
    held.begin(0, "think");
    held.on(1, &request_start(1));
    held.on(2, &thinking("Hmm."));
    held
}

/// The end lets the trace's part go, and keeps the thought.
#[test]
fn a_turn_that_ends_thinking_lets_its_part_go() {
    let mut held = thinking_turn();
    held.on(3, &AgentEvent::TurnIdle);
    let text = held.transcript.state_text();
    assert!(text.contains("\nactive_block: Some(Thinking"), "{text}");
    assert!(text.contains("\nactive_part: None\n"), "{text}");
}

/// An abandon drops the thought.
#[test]
fn an_abandon_while_thinking_drops_the_thought() {
    let mut held = thinking_turn();
    held.transcript.abandon();
    let text = held.transcript.state_text();
    assert!(text.contains("\nactive_block: None\n"), "{text}");
}

/// A turn that holds calls no step settles: `f`, drawn by the frontend with
/// no block of the reducer's ([`Transcript::record_started`]) and renamed by
/// a question with other arguments, so the model's own are kept; and `x`,
/// settled as stopped and then announced by the frontend, so its
/// announcement outlives the settling. The end's settling of the running
/// steps reaches none of them: only its own clears forget them.
fn unreached_calls() -> Held {
    let mut held = Held::new();
    held.begin(0, "unreached");
    held.on(1, &request_start(1));
    let ls = serde_json::json!({"command": "ls -a"});
    held.transcript.record_started(
        "f".to_string(),
        Started {
            name: "bash".to_string(),
            label: capabilities_core::tool_label("bash", &ls),
            args: ls,
            at: held.at(2),
        },
    );
    held.on(3, &ask("f", "ls -la"));
    let pwd = serde_json::json!({"command": "pwd"});
    let unstarted = Unstarted::new(
        "bash".to_string(),
        capabilities_core::tool_label("bash", &pwd),
        pwd,
    );
    held.transcript
        .settle_unfinished("x", UnfinishedStep::Stopped, Some(unstarted.clone()));
    held.transcript.announce(
        "x",
        Unstarted {
            since: Some(held.at(4)),
            ..unstarted
        },
    );
    assert_eq!(calls_text(&held.transcript), UNREACHED);
    held
}

/// The lines of [`Transcript::state_text`] that show the calls started,
/// announced and renamed.
fn calls_text(transcript: &Transcript) -> String {
    transcript
        .state_text()
        .lines()
        .filter(|line| {
            ["live.started: ", "live.announced: ", "live.models_own: "]
                .iter()
                .any(|name| line.starts_with(name))
        })
        .fold(String::new(), |mut text, line| {
            text.push_str(line);
            text.push('\n');
            text
        })
}

const UNREACHED: &str = r#"live.started: [f: bash ToolLabel { verb: "Run", target: Text("ls -la") } {"command":"ls -la"} at 2]
live.announced: [x: bash ToolLabel { verb: "Run", target: Text("pwd") } {"command":"pwd"} since 4]
live.models_own: [f: ToolLabel { verb: "Run", target: Text("ls -a") } {"command":"ls -a"}]
"#;

const FORGOTTEN: &str = "live.started: []\nlive.announced: []\nlive.models_own: []\n";

/// The end forgets the calls its settling does not reach.
#[test]
fn a_turn_end_forgets_the_calls_no_step_holds() {
    let mut held = unreached_calls();
    held.on(5, &AgentEvent::TurnIdle);
    assert_eq!(calls_text(&held.transcript), FORGOTTEN);
}

/// An abandon ends the turn the same way, and forgets them too.
#[test]
fn an_abandon_forgets_the_calls_no_step_holds() {
    let mut held = unreached_calls();
    held.transcript.abandon();
    assert_eq!(calls_text(&held.transcript), FORGOTTEN);
}

#[test]
fn a_second_begin_leaves_the_stated_state() {
    let mut held = busy();
    held.on(LATER + 30, &request_end(2, 10, 2, 0, 5));
    held.begin(LATER + 31, "again");
    assert_eq!(held.transcript.state_text(), BEGUN_AGAIN);
}

const CLEARED: &str = r#"pending_blocks: []
transcript_cells: []
active_block: None
running_steps: []
held_steps: []
live.streaming: true
live.began: 60010
live.phase: Thinking
live.phase_at: 60029
live.out_tokens: 7
live.redo: None
live.stopped: None
live.started: [b: bash ToolLabel { verb: "Run", target: Text("echo hi there") } {"command":"echo hi there"} at 60024]
live.announced: [q: bash ToolLabel { verb: "Run", target: Text("echo hi") } {"command":"echo hi"} since 60026]
live.settled: ["d"]
live.work: Tally { steps: 3, added: 2, removed: 1 }
live.models_own: [b: ToolLabel { verb: "Run", target: Text("echo hi") } {"command":"echo hi"}]
live.thinking_began: -
last_response: ""
copy_continues: false
reply_turn: None
next_id: 4
taken_cap: 2
at: -
dropped: 0
marks: 0
narration_solid: 11
line_counts: []
node_ids: 38
active_part: None
sent: kept [] order {} bytes 0 tick 0 bound 8388608 last None
early: None
session: Some("s")
provider: Some("omlx")
window_runs: []
window_marked: []
restored: []
"#;

const ABANDONED_STEPS: &str = r#"[ToolCall { call_id: "d", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Error, result: Some("{\"code\":\"error\",\"error\":\"Ended without a result\"}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(2) }, ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi there") }, args: Object {"command": String("echo hi there")}, status: Error, result: Some("{\"code\":\"error\",\"error\":\"Stopped before it finished\"}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(0) }, ToolCall { call_id: "q", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Error, result: Some("{\"code\":\"error\",\"error\":\"Stopped before it finished\"}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(0) }]"#;

const ABANDONED: &str = r#"pending_blocks: []
transcript_cells: [TakenBlock { id: 2, block: RejectedDraft { text: "A draft.", capability: "grounding", reason: "unsupported claim\nquote the search", continues: false } }, TakenBlock { id: 3, block: ToolCall { call_id: "e", name: "edit", label: ToolLabel { verb: "Edit", target: Path("src/b.rs") }, args: Object {"path": String("src/b.rs")}, status: Done, result: Some("{\"code\":\"ok\",\"data\":{\"path\":\"src/b.rs\",\"before\":\"one\\ntwo\\n\",\"after\":\"one\\n2\\nthree\\n\"}}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(1) } }]
active_block: None
running_steps: []
held_steps: [ToolCall { call_id: "r", name: "read", label: ToolLabel { verb: "Read", target: Path("src/a.rs") }, args: Object {"path": String("src/a.rs")}, status: Done, result: Some("{\"code\":\"ok\",\"data\":{\"content\":\"a\\nb\\n\"}}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(1) }]
live.streaming: false
live.began: -
live.phase: Working
live.phase_at: 60029
live.out_tokens: 7
live.redo: Some(Resume)
live.stopped: Some(Failed)
live.started: []
live.announced: []
live.settled: []
live.work: Tally { steps: 5, added: 2, removed: 1 }
live.models_own: []
live.thinking_began: -
last_response: "Now this."
copy_continues: true
reply_turn: Some(0)
next_id: 4
taken_cap: 2
at: -
dropped: 2
marks[0]: start 0 message Some("do it all") began 60010 ended _ closed_at Some(12) saved false wall 1764431149010
marks[0].log: TraceLog { you: NodeId(7), end: NodeId(8), loose_fold: NodeId(9), gap: NodeId(10), requests: [RequestLog { id: NodeId(12), fold: NodeId(13), n: 1, model: "nemotron", began: 60011, ended: Some(60022), ending: None, usage: Usage { input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, cache_creation_tokens: 0 }, cache_reported: false, usage_reported: false, first_token_ms: None, stop: None, broke: None, watch: None, head: "A draft.I will run it.", drafted: Some(60014), sent: Some(SentRefs { system: (Version(23671645077906214446850304528054128315), 13), blocks: [], tools: [], tail: [], reasoning: None, max_tokens: None, tool_choice: Auto, from: [SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }] }) }, RequestLog { id: NodeId(27), fold: NodeId(28), n: 2, model: "nemotron", began: 60022, ended: Some(_), ending: None, usage: Usage { input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, cache_creation_tokens: 0 }, cache_reported: false, usage_reported: false, first_token_ms: None, stop: None, broke: None, watch: None, head: "Now this.", drafted: None, sent: Some(SentRefs { system: (Version(23671645077906214446850304528054128315), 13), blocks: [], tools: [], tail: [], reasoning: None, max_tokens: None, tool_choice: Auto, from: [SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }] }) }], calls: [CallLog { id: NodeId(20), call_id: "e", nth: 0, request: Some(1), name: "edit", label: ToolLabel { verb: "Edit", target: Path("src/b.rs") }, began: 60015, ended: Some(60016), status: Some(Done), size: "", rewrite: None, held: None }, CallLog { id: NodeId(22), call_id: "r", nth: 0, request: Some(1), name: "read", label: ToolLabel { verb: "Read", target: Path("src/a.rs") }, began: 60017, ended: Some(60018), status: Some(Done), size: "", rewrite: None, held: None }, CallLog { id: NodeId(24), call_id: "d", nth: 0, request: Some(1), name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, began: 60019, ended: Some(60021), status: Some(Failed), size: "", rewrite: None, held: None }, CallLog { id: NodeId(30), call_id: "b", nth: 0, request: Some(2), name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi there") }, began: 60024, ended: Some(_), status: Some(Stopped), size: "", rewrite: None, held: None }, CallLog { id: NodeId(35), call_id: "q", nth: 0, request: Some(2), name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, began: 60027, ended: Some(_), status: Some(Stopped), size: "", rewrite: None, held: None }], waits: [WaitLog { id: NodeId(31), call: NodeId(30), began: 60025, ended: Some(_), allowed: None, for_session: false, rule: None, findings: [] }, WaitLog { id: NodeId(34), call: NodeId(35), began: 60027, ended: Some(_), allowed: None, for_session: false, rule: None, findings: [] }], parts: [PartLog { id: NodeId(15), kind: Thinking, request: Some(1), began: 60012, ended: Some(60013), head: "First this.", shown: true, continues: false }, PartLog { id: NodeId(17), kind: Draft { capability: "grounding", reason: "unsupported claim\nquote the search" }, request: Some(1), began: 60013, ended: Some(60014), head: "", shown: true, continues: false }, PartLog { id: NodeId(25), kind: Text, request: Some(1), began: 60020, ended: Some(60021), head: "I will run it.", shown: true, continues: false }, PartLog { id: NodeId(37), kind: Text, request: Some(2), began: 60028, ended: Some(60029), head: "Now this.", shown: true, continues: false }, PartLog { id: NodeId(38), kind: Thinking, request: Some(2), began: 60029, ended: Some(_), head: "Then this.", shown: true, continues: false }], asides: [], prompts: [PromptLog { id: NodeId(11), request: NodeId(12), began: 60011, facts: PromptFacts { n: 1, initial: true, system: true, tools: true, context: true, since: None, system_bytes: 13, system_lines: Some(1), lines: None, offered: 0, added: [], removed: [], changed: [], blocks: [], blocks_changed: [], reasoning: "not asked", tool_choice: Auto }, refs: SentRefs { system: (Version(23671645077906214446850304528054128315), 13), blocks: [], tools: [], tail: [], reasoning: None, max_tokens: None, tool_choice: Auto, from: [SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }] }, before: None }], nudges: [], changes: [], local: [], shed: None, unplaced: {}, current: Some(2), totals: None }
marks[0].not_kept: []
marks: 1
narration_solid: 11
line_counts: [(CallRef { turn: 0, id: "e", nth: 0 }, Some((2, 1))), (CallRef { turn: 0, id: "r", nth: 0 }, None)]
node_ids: 40
active_part: None
sent: kept [(Version(23671645077906214446850304528054128315), (Text("You are lulu."), 2, 13))] order {2: Version(23671645077906214446850304528054128315)} bytes 13 tick 2 bound 8388608 last Some((SentRefs { system: (Version(23671645077906214446850304528054128315), 13), blocks: [], tools: [], tail: [], reasoning: None, max_tokens: None, tool_choice: Auto, from: [SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }] }, Some(0), 2))
early: Some(TraceLog { you: NodeId(3), end: NodeId(4), loose_fold: NodeId(5), gap: NodeId(6), requests: [], calls: [], waits: [], parts: [], asides: [], prompts: [], nudges: [], changes: [ChangeLog { id: NodeId(2), change: Setting { setting: Mode, was: Some("manual"), is: "auto" }, at: 60002, placed: Before }], local: [], shed: None, unplaced: {}, current: None, totals: None })
session: Some("s")
provider: Some("omlx")
window_runs: [w1: bash ToolLabel { verb: "Run", target: Text("ls") } at 60001]
window_marked: ["w2"]
restored: [("r0", Restored { turn: 0, old_base: 1, new_base: 1 })]
"#;

const BEGUN_AGAIN: &str = r#"pending_blocks: [Text { text: "I will run it." }, ToolCall { call_id: "d", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Error, result: Some("{\"code\":\"error\",\"error\":\"Ended without a result\"}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(2) }, Incomplete { ending: TurnIncomplete { reason: Truncated, promised: "NAME", recovery_spent: false } }, Text { text: "Now this." }, UserBar { text: "again", verb_len: None }]
transcript_cells: [TakenBlock { id: 2, block: RejectedDraft { text: "A draft.", capability: "grounding", reason: "unsupported claim\nquote the search", continues: false } }, TakenBlock { id: 3, block: ToolCall { call_id: "e", name: "edit", label: ToolLabel { verb: "Edit", target: Path("src/b.rs") }, args: Object {"path": String("src/b.rs")}, status: Done, result: Some("{\"code\":\"ok\",\"data\":{\"path\":\"src/b.rs\",\"before\":\"one\\ntwo\\n\",\"after\":\"one\\n2\\nthree\\n\"}}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(1) } }]
active_block: None
running_steps: [ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi there") }, args: Object {"command": String("echo hi there")}, status: Running, result: None, progress: Progress { text: "", spent: false }, elapsed_ms: None }]
held_steps: [ToolCall { call_id: "r", name: "read", label: ToolLabel { verb: "Read", target: Path("src/a.rs") }, args: Object {"path": String("src/a.rs")}, status: Done, result: Some("{\"code\":\"ok\",\"data\":{\"content\":\"a\\nb\\n\"}}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(1) }]
live.streaming: true
live.began: 60031
live.phase: Reading
live.phase_at: 60031
live.out_tokens: 0
live.redo: None
live.stopped: None
live.started: []
live.announced: []
live.settled: []
live.work: Tally { steps: 0, added: 0, removed: 0 }
live.models_own: []
live.thinking_began: 60029
last_response: "Now this."
copy_continues: false
reply_turn: Some(0)
next_id: 4
taken_cap: 2
at: -
dropped: 2
marks[0]: start 0 message Some("do it all") began 60010 ended 60031 closed_at Some(10) saved false wall 1764431149010
marks[0].log: TraceLog { you: NodeId(7), end: NodeId(8), loose_fold: NodeId(9), gap: NodeId(10), requests: [RequestLog { id: NodeId(12), fold: NodeId(13), n: 1, model: "nemotron", began: 60011, ended: Some(60022), ending: None, usage: Usage { input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, cache_creation_tokens: 0 }, cache_reported: false, usage_reported: false, first_token_ms: None, stop: None, broke: None, watch: None, head: "A draft.I will run it.", drafted: Some(60014), sent: Some(SentRefs { system: (Version(23671645077906214446850304528054128315), 13), blocks: [], tools: [], tail: [], reasoning: None, max_tokens: None, tool_choice: Auto, from: [SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }] }) }, RequestLog { id: NodeId(27), fold: NodeId(28), n: 2, model: "nemotron", began: 60022, ended: Some(60030), ending: Some(Answered), usage: Usage { input_tokens: 10, output_tokens: 2, cache_read_tokens: 0, cache_creation_tokens: 0 }, cache_reported: true, usage_reported: true, first_token_ms: Some(5), stop: Some(EndTurn), broke: None, watch: None, head: "Now this.", drafted: None, sent: Some(SentRefs { system: (Version(23671645077906214446850304528054128315), 13), blocks: [], tools: [], tail: [], reasoning: None, max_tokens: None, tool_choice: Auto, from: [SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }] }) }], calls: [CallLog { id: NodeId(20), call_id: "e", nth: 0, request: Some(1), name: "edit", label: ToolLabel { verb: "Edit", target: Path("src/b.rs") }, began: 60015, ended: Some(60016), status: Some(Done), size: "", rewrite: None, held: None }, CallLog { id: NodeId(22), call_id: "r", nth: 0, request: Some(1), name: "read", label: ToolLabel { verb: "Read", target: Path("src/a.rs") }, began: 60017, ended: Some(60018), status: Some(Done), size: "", rewrite: None, held: None }, CallLog { id: NodeId(24), call_id: "d", nth: 0, request: Some(1), name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, began: 60019, ended: Some(60021), status: Some(Failed), size: "", rewrite: None, held: None }, CallLog { id: NodeId(30), call_id: "b", nth: 0, request: Some(2), name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi there") }, began: 60024, ended: Some(60031), status: Some(Stopped), size: "", rewrite: None, held: None }, CallLog { id: NodeId(35), call_id: "q", nth: 0, request: Some(2), name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, began: 60027, ended: Some(60031), status: Some(Stopped), size: "", rewrite: None, held: None }], waits: [WaitLog { id: NodeId(31), call: NodeId(30), began: 60025, ended: Some(60031), allowed: None, for_session: false, rule: None, findings: [] }, WaitLog { id: NodeId(34), call: NodeId(35), began: 60027, ended: Some(60031), allowed: None, for_session: false, rule: None, findings: [] }], parts: [PartLog { id: NodeId(15), kind: Thinking, request: Some(1), began: 60012, ended: Some(60013), head: "First this.", shown: true, continues: false }, PartLog { id: NodeId(17), kind: Draft { capability: "grounding", reason: "unsupported claim\nquote the search" }, request: Some(1), began: 60013, ended: Some(60014), head: "", shown: true, continues: false }, PartLog { id: NodeId(25), kind: Text, request: Some(1), began: 60020, ended: Some(60021), head: "I will run it.", shown: true, continues: false }, PartLog { id: NodeId(37), kind: Text, request: Some(2), began: 60028, ended: Some(60029), head: "Now this.", shown: true, continues: false }, PartLog { id: NodeId(38), kind: Thinking, request: Some(2), began: 60029, ended: Some(60031), head: "Then this.", shown: true, continues: false }], asides: [], prompts: [PromptLog { id: NodeId(11), request: NodeId(12), began: 60011, facts: PromptFacts { n: 1, initial: true, system: true, tools: true, context: true, since: None, system_bytes: 13, system_lines: Some(1), lines: None, offered: 0, added: [], removed: [], changed: [], blocks: [], blocks_changed: [], reasoning: "not asked", tool_choice: Auto }, refs: SentRefs { system: (Version(23671645077906214446850304528054128315), 13), blocks: [], tools: [], tail: [], reasoning: None, max_tokens: None, tool_choice: Auto, from: [SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }] }, before: None }], nudges: [], changes: [], local: [], shed: None, unplaced: {}, current: Some(2), totals: None }
marks[0].not_kept: []
marks[1]: start 10 message Some("again") began 60031 ended - closed_at None saved false wall 1764431149031
marks[1].log: TraceLog { you: NodeId(39), end: NodeId(40), loose_fold: NodeId(41), gap: NodeId(42), requests: [], calls: [], waits: [], parts: [], asides: [], prompts: [], nudges: [], changes: [], local: [], shed: None, unplaced: {}, current: None, totals: None }
marks[1].not_kept: []
marks: 2
narration_solid: 0
line_counts: [(CallRef { turn: 0, id: "e", nth: 0 }, Some((2, 1))), (CallRef { turn: 0, id: "r", nth: 0 }, None)]
node_ids: 42
active_part: None
sent: kept [(Version(23671645077906214446850304528054128315), (Text("You are lulu."), 2, 13))] order {2: Version(23671645077906214446850304528054128315)} bytes 13 tick 2 bound 8388608 last Some((SentRefs { system: (Version(23671645077906214446850304528054128315), 13), blocks: [], tools: [], tail: [], reasoning: None, max_tokens: None, tool_choice: Auto, from: [SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }] }, Some(0), 2))
early: Some(TraceLog { you: NodeId(3), end: NodeId(4), loose_fold: NodeId(5), gap: NodeId(6), requests: [], calls: [], waits: [], parts: [], asides: [], prompts: [], nudges: [], changes: [ChangeLog { id: NodeId(2), change: Setting { setting: Mode, was: Some("manual"), is: "auto" }, at: 60002, placed: Before }], local: [], shed: None, unplaced: {}, current: None, totals: None })
session: Some("s")
provider: Some("omlx")
window_runs: [w1: bash ToolLabel { verb: "Run", target: Text("ls") } at 60001]
window_marked: ["w2"]
restored: [("r0", Restored { turn: 0, old_base: 1, new_base: 1 })]
"#;

const ENDED: &str = r#"pending_blocks: [Text { text: "I will run it." }, ToolCall { call_id: "d", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Error, result: Some("{\"code\":\"error\",\"error\":\"Ended without a result\"}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(2) }, Incomplete { ending: TurnIncomplete { reason: Truncated, promised: "NAME", recovery_spent: false } }, Text { text: "Now this." }, Thinking { text: "Then this.", elapsed_ms: Some(1) }, ToolCall { call_id: "b", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi there") }, args: Object {"command": String("echo hi there")}, status: Error, result: Some("{\"code\":\"error\",\"error\":\"Stopped before it finished\"}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(6) }, ToolCall { call_id: "q", name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, args: Object {"command": String("echo hi")}, status: Error, result: Some("{\"code\":\"error\",\"error\":\"Stopped before it finished\"}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(4) }]
transcript_cells: [TakenBlock { id: 2, block: RejectedDraft { text: "A draft.", capability: "grounding", reason: "unsupported claim\nquote the search", continues: false } }, TakenBlock { id: 3, block: ToolCall { call_id: "e", name: "edit", label: ToolLabel { verb: "Edit", target: Path("src/b.rs") }, args: Object {"path": String("src/b.rs")}, status: Done, result: Some("{\"code\":\"ok\",\"data\":{\"path\":\"src/b.rs\",\"before\":\"one\\ntwo\\n\",\"after\":\"one\\n2\\nthree\\n\"}}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(1) } }]
active_block: None
running_steps: []
held_steps: [ToolCall { call_id: "r", name: "read", label: ToolLabel { verb: "Read", target: Path("src/a.rs") }, args: Object {"path": String("src/a.rs")}, status: Done, result: Some("{\"code\":\"ok\",\"data\":{\"content\":\"a\\nb\\n\"}}"), progress: Progress { text: "", spent: false }, elapsed_ms: Some(1) }]
live.streaming: false
live.began: -
live.phase: Working
live.phase_at: 60030
live.out_tokens: 7
live.redo: Some(Resume)
live.stopped: Some(Failed)
live.started: []
live.announced: []
live.settled: []
live.work: Tally { steps: 5, added: 2, removed: 1 }
live.models_own: []
live.thinking_began: -
last_response: "Now this."
copy_continues: true
reply_turn: Some(0)
next_id: 4
taken_cap: 2
at: -
dropped: 2
marks[0]: start 0 message Some("do it all") began 60010 ended 60030 closed_at Some(12) saved false wall 1764431149010
marks[0].log: TraceLog { you: NodeId(7), end: NodeId(8), loose_fold: NodeId(9), gap: NodeId(10), requests: [RequestLog { id: NodeId(12), fold: NodeId(13), n: 1, model: "nemotron", began: 60011, ended: Some(60022), ending: None, usage: Usage { input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, cache_creation_tokens: 0 }, cache_reported: false, usage_reported: false, first_token_ms: None, stop: None, broke: None, watch: None, head: "A draft.I will run it.", drafted: Some(60014), sent: Some(SentRefs { system: (Version(23671645077906214446850304528054128315), 13), blocks: [], tools: [], tail: [], reasoning: None, max_tokens: None, tool_choice: Auto, from: [SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }] }) }, RequestLog { id: NodeId(27), fold: NodeId(28), n: 2, model: "nemotron", began: 60022, ended: Some(60030), ending: None, usage: Usage { input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, cache_creation_tokens: 0 }, cache_reported: false, usage_reported: false, first_token_ms: None, stop: None, broke: None, watch: None, head: "Now this.", drafted: None, sent: Some(SentRefs { system: (Version(23671645077906214446850304528054128315), 13), blocks: [], tools: [], tail: [], reasoning: None, max_tokens: None, tool_choice: Auto, from: [SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }] }) }], calls: [CallLog { id: NodeId(20), call_id: "e", nth: 0, request: Some(1), name: "edit", label: ToolLabel { verb: "Edit", target: Path("src/b.rs") }, began: 60015, ended: Some(60016), status: Some(Done), size: "", rewrite: None, held: None }, CallLog { id: NodeId(22), call_id: "r", nth: 0, request: Some(1), name: "read", label: ToolLabel { verb: "Read", target: Path("src/a.rs") }, began: 60017, ended: Some(60018), status: Some(Done), size: "", rewrite: None, held: None }, CallLog { id: NodeId(24), call_id: "d", nth: 0, request: Some(1), name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, began: 60019, ended: Some(60021), status: Some(Failed), size: "", rewrite: None, held: None }, CallLog { id: NodeId(30), call_id: "b", nth: 0, request: Some(2), name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi there") }, began: 60024, ended: Some(60030), status: Some(Stopped), size: "", rewrite: None, held: None }, CallLog { id: NodeId(35), call_id: "q", nth: 0, request: Some(2), name: "bash", label: ToolLabel { verb: "Run", target: Text("echo hi") }, began: 60027, ended: Some(60030), status: Some(Stopped), size: "", rewrite: None, held: None }], waits: [WaitLog { id: NodeId(31), call: NodeId(30), began: 60025, ended: Some(60030), allowed: None, for_session: false, rule: None, findings: [] }, WaitLog { id: NodeId(34), call: NodeId(35), began: 60027, ended: Some(60030), allowed: None, for_session: false, rule: None, findings: [] }], parts: [PartLog { id: NodeId(15), kind: Thinking, request: Some(1), began: 60012, ended: Some(60013), head: "First this.", shown: true, continues: false }, PartLog { id: NodeId(17), kind: Draft { capability: "grounding", reason: "unsupported claim\nquote the search" }, request: Some(1), began: 60013, ended: Some(60014), head: "", shown: true, continues: false }, PartLog { id: NodeId(25), kind: Text, request: Some(1), began: 60020, ended: Some(60021), head: "I will run it.", shown: true, continues: false }, PartLog { id: NodeId(37), kind: Text, request: Some(2), began: 60028, ended: Some(60029), head: "Now this.", shown: true, continues: false }, PartLog { id: NodeId(38), kind: Thinking, request: Some(2), began: 60029, ended: Some(60030), head: "Then this.", shown: true, continues: false }], asides: [], prompts: [PromptLog { id: NodeId(11), request: NodeId(12), began: 60011, facts: PromptFacts { n: 1, initial: true, system: true, tools: true, context: true, since: None, system_bytes: 13, system_lines: Some(1), lines: None, offered: 0, added: [], removed: [], changed: [], blocks: [], blocks_changed: [], reasoning: "not asked", tool_choice: Auto }, refs: SentRefs { system: (Version(23671645077906214446850304528054128315), 13), blocks: [], tools: [], tail: [], reasoning: None, max_tokens: None, tool_choice: Auto, from: [SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }] }, before: None }], nudges: [], changes: [], local: [], shed: None, unplaced: {}, current: Some(2), totals: None }
marks[0].not_kept: []
marks: 1
narration_solid: 11
line_counts: [(CallRef { turn: 0, id: "e", nth: 0 }, Some((2, 1))), (CallRef { turn: 0, id: "r", nth: 0 }, None)]
node_ids: 40
active_part: None
sent: kept [(Version(23671645077906214446850304528054128315), (Text("You are lulu."), 2, 13))] order {2: Version(23671645077906214446850304528054128315)} bytes 13 tick 2 bound 8388608 last Some((SentRefs { system: (Version(23671645077906214446850304528054128315), 13), blocks: [], tools: [], tail: [], reasoning: None, max_tokens: None, tool_choice: Auto, from: [SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }, SentOrigin { turn: Some(0), n: 1, node: Some(NodeId(11)) }] }, Some(0), 2))
early: Some(TraceLog { you: NodeId(3), end: NodeId(4), loose_fold: NodeId(5), gap: NodeId(6), requests: [], calls: [], waits: [], parts: [], asides: [], prompts: [], nudges: [], changes: [ChangeLog { id: NodeId(2), change: Setting { setting: Mode, was: Some("manual"), is: "auto" }, at: 60002, placed: Before }], local: [], shed: None, unplaced: {}, current: None, totals: None })
session: Some("s")
provider: Some("omlx")
window_runs: [w1: bash ToolLabel { verb: "Run", target: Text("ls") } at 60001]
window_marked: ["w2"]
restored: [("r0", Restored { turn: 0, old_base: 1, new_base: 1 })]
"#;

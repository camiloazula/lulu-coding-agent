//! A turn's trace kept on disk and read back: a conversation of
//! every shape the trace draws, recorded as the session layer records it,
//! written and read as the record's lines, and replayed into a fresh
//! reducer, gives the same turns, trace and walk; what the record does not
//! keep by design is said not kept.
use std::sync::Arc;

use capabilities_core::{TraceFile, TraceLine};

use super::support::{ask_bash, end_ok, request_end, start_bash, start_read, text_delta, Held};
use crate::conversation::sent::{RequestSent, Source};
use crate::turn::trace::{NotKept, RecordWriter, Recorded, StepRef};
use crate::turn::{Block, Unstarted};
use crate::{AgentErrorSource, AgentEvent, ModelRef, NudgeKind};

mod golden;
mod held;
mod reads;
mod round_trip;

/// The session layer's writer ([`RecordWriter`], the one its recorder
/// uses) told of each turn as it ends, and the lines it gave.
#[derive(Default)]
struct Rec {
    writer: RecordWriter,
    /// How many blocks each turn had when it was recorded: a notice a
    /// frontend adds between turns (a `/compact`'s) is its own, not the
    /// turn's record.
    blocks: Vec<usize>,
    lines: Vec<TraceLine>,
}

impl Rec {
    fn turn_ended(&mut self, held: &Held, turn: usize, run: &str) {
        self.lines
            .extend(self.writer.turn_lines(&held.transcript, turn, run));
        self.blocks.resize(turn + 1, 0);
        self.blocks[turn] = held.transcript.turn_view(turn).unwrap().blocks.len();
    }

    /// The record as a frontend reads it back: written as JSON lines and
    /// parsed again.
    fn read(&self) -> Recorded {
        let text: String = self
            .lines
            .iter()
            .map(|line| serde_json::to_string(line).unwrap() + "\n")
            .collect();
        let lines = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        Recorded::read(&TraceFile { lines, skipped: 0 })
    }
}

fn idle() -> AgentEvent {
    AgentEvent::TurnIdle
}

fn done() -> AgentEvent {
    AgentEvent::Done {
        input_tokens: 40,
        output_tokens: 7,
    }
}

fn sent(n: u32, system: &str, tool: bool) -> AgentEvent {
    let mut sent = RequestSent::of_system(system).with_block(
        Source::Capability("workspace-context".to_string()),
        "Today is Tuesday.",
        false,
    );
    if tool {
        sent = sent.with_tool("read", "Read a file.");
    }
    AgentEvent::RequestStart {
        n,
        model: "nemotron".to_string(),
        sent: Arc::new(sent),
    }
}

fn thinking(data: &str) -> AgentEvent {
    AgentEvent::ThinkingDelta {
        data: data.to_string(),
    }
}

fn model(id: &str) -> Option<ModelRef> {
    format!("omlx:{id}").parse().ok()
}

/// A conversation of every shape: its turns' messages and runs, and the
/// last instant it was read at.
#[expect(clippy::too_many_lines, reason = "over the 120-line function limit")]
fn conversation(rec: &mut Rec) -> (Held, Vec<(&'static str, &'static str)>, u64) {
    let mut held = Held::new();
    let mut turns = Vec::new();
    let mut at = 0;
    let turn = |turns: &mut Vec<(&'static str, &'static str)>,
                held: &mut Held,
                rec: &mut Rec,
                message: &'static str,
                run: &'static str,
                events: Vec<(u64, AgentEvent)>,
                at: &mut u64| {
        let n = held.transcript.turn_count();
        held.begin(*at, message);
        for (ms, event) in events {
            held.on(*at + ms, &event);
        }
        *at += 1_000;
        rec.turn_ended(held, n, run);
        turns.push((message, run));
    };
    // A plain answer, with a thought and the conversation's first prompt.
    turn(
        &mut turns,
        &mut held,
        rec,
        "hi",
        "r1",
        vec![
            (5, sent(1, "You are lulu.", false)),
            (10, thinking("Say hello.\nThen stop.")),
            (30, text_delta("Hello.")),
            (40, request_end(1, 100, 5, 20, 12)),
            (45, done()),
            (50, idle()),
        ],
        &mut at,
    );
    // Between turns: a model switch and a compaction, drawn after turn 1.
    held.on(
        at - 400,
        &AgentEvent::ModelChanged {
            was: model("a"),
            is: model("b"),
        },
    );
    held.on(
        at - 300,
        &AgentEvent::Compacted {
            before: 40,
            after: 6,
            in_turn: false,
            summary: None,
        },
    );
    // A fan of three reads, a prompt that changed (a tool), then the answer.
    turn(
        &mut turns,
        &mut held,
        rec,
        "read three",
        "r2",
        vec![
            (5, sent(1, "You are lulu.", true)),
            (10, text_delta("Reading.\n")),
            (20, request_end(1, 100, 5, 0, 8)),
            (30, start_read("a", "src/a.rs")),
            (31, start_read("b", "src/b.rs")),
            (32, start_read("c", "src/c.rs")),
            (40, end_ok("a")),
            (41, end_ok("b")),
            (42, end_ok("c")),
            (50, sent(2, "You are lulu.", true)),
            (60, text_delta("All three read.")),
            (70, request_end(2, 120, 5, 100, 9)),
            (80, done()),
            (90, idle()),
        ],
        &mut at,
    );
    // A fold of six reads, a hook, a nudge, a setting, a shed and a cut.
    let mut fold = vec![
        (5, sent(1, "You are lulu, now longer.", true)),
        (
            6,
            AgentEvent::HookRunning {
                label: Some("grounding".to_string()),
            },
        ),
        (9, AgentEvent::HookRunning { label: None }),
        (20, request_end(1, 100, 5, 0, 8)),
    ];
    for (index, id) in ["f1", "f2", "f3", "f4", "f5", "f6"].into_iter().enumerate() {
        let index = u64::try_from(index).unwrap();
        fold.push((30 + index, start_read(id, &format!("src/{id}.rs"))));
        fold.push((40 + index, end_ok(id)));
    }
    fold.extend([
        (
            50,
            AgentEvent::Nudged {
                kind: NudgeKind::Announced,
                text: Some("Make the call now.".to_string()),
                calls: Vec::new(),
            },
        ),
        (
            52,
            AgentEvent::SessionSettingChanged {
                session_id: "s".to_string(),
                name: "mode".to_string(),
                value: "auto".to_string(),
                was: Some("manual".to_string()),
            },
        ),
        (
            55,
            AgentEvent::Shed {
                n: 2,
                results: 2,
                tokens: 900,
                calls: vec!["Read src/f1.rs".to_string()],
            },
        ),
        (60, sent(2, "You are lulu, now longer.", true)),
        (
            61,
            AgentEvent::PromptCut {
                expected: 9_000,
                reported: 4_000,
            },
        ),
        (70, text_delta("Six read.")),
        (80, request_end(2, 120, 5, 100, 9)),
        (85, done()),
        (90, idle()),
    ]);
    turn(&mut turns, &mut held, rec, "read six", "r3", fold, &mut at);
    // A wait on you, allowed, and a draft sent back.
    turn(
        &mut turns,
        &mut held,
        rec,
        "run it",
        "r4",
        vec![
            (5, sent(1, "You are lulu, now longer.", true)),
            (10, request_end(1, 100, 5, 0, 8)),
            (20, ask_bash("x")),
            (30, AgentEvent::TurnIdle),
        ],
        &mut at,
    );
    // (A turn that waited: its own script, the answer on the held clock.)
    let n = held.transcript.turn_count();
    held.begin(at, "run it again");
    held.on(at + 5, &sent(1, "You are lulu, now longer.", true));
    held.on(at + 10, &request_end(1, 100, 5, 0, 8));
    held.on(at + 20, &ask_bash("y"));
    let asked = held.at(at + 400);
    held.transcript.answer_question(
        "y",
        crate::ApprovalAnswer::AllowOnce,
        Unstarted::new(
            "bash".into(),
            capabilities_core::tool_label("bash", &serde_json::json!({"command": "echo hi"})),
            serde_json::json!({"command": "echo hi"}),
        ),
        asked,
    );
    held.on(at + 410, &start_bash("y"));
    held.on(at + 450, &end_ok("y"));
    held.on(at + 460, &sent(2, "You are lulu, now longer.", true));
    held.on(at + 470, &text_delta("Ran it, with a draft."));
    held.on(
        at + 480,
        &AgentEvent::DraftRejected {
            capability: "grounding".to_string(),
            reason: "unsupported\nsay less".to_string(),
            draft_solid_bytes: None,
        },
    );
    held.on(at + 490, &text_delta("Ran it."));
    held.on(at + 500, &request_end(2, 120, 5, 100, 9));
    held.on(at + 510, &done());
    held.on(at + 520, &idle());
    at += 1_000;
    rec.turn_ended(&held, n, "r5");
    turns.push(("run it again", "r5"));
    // A failed turn.
    turn(
        &mut turns,
        &mut held,
        rec,
        "fail",
        "r6",
        vec![
            (5, sent(1, "You are lulu, now longer.", true)),
            (10, text_delta("Trying")),
            (
                20,
                AgentEvent::Error {
                    source: AgentErrorSource::Run,
                    message: "the server went away".to_string(),
                },
            ),
            (25, idle()),
        ],
        &mut at,
    );
    // A turn stopped by a deny.
    let n = held.transcript.turn_count();
    held.begin(at, "deny it");
    held.on(at + 5, &sent(1, "You are lulu, now longer.", true));
    held.on(at + 10, &request_end(1, 100, 5, 0, 8));
    held.on(at + 20, &ask_bash("z"));
    let denied = held.at(at + 300);
    held.transcript.answer_question(
        "z",
        crate::ApprovalAnswer::Deny,
        Unstarted::new(
            "bash".into(),
            capabilities_core::tool_label("bash", &serde_json::json!({"command": "echo hi"})),
            serde_json::json!({"command": "echo hi"}),
        ),
        denied,
    );
    held.on(
        at + 310,
        &AgentEvent::Error {
            source: AgentErrorSource::Cancel,
            message: "Cancelled".to_string(),
        },
    );
    held.on(at + 320, &idle());
    at += 1_000;
    rec.turn_ended(&held, n, "r7");
    turns.push(("deny it", "r7"));
    // A stream that broke during a call: a long text, the call the server
    // delivered, its own error, and no usage.
    turn(
        &mut turns,
        &mut held,
        rec,
        "quote it",
        "r8",
        vec![
            (5, sent(1, "You are lulu, now longer.", true)),
            (10, text_delta(&long_text())),
            (20, broken_end(1)),
            (
                22,
                AgentEvent::TurnIncomplete {
                    ending: crate::TurnIncomplete {
                        reason: crate::IncompleteReason::Truncated,
                        promised: "NAME".to_string(),
                        recovery_spent: false,
                    },
                },
            ),
            (24, done()),
            (25, idle()),
        ],
        &mut at,
    );
    (held, turns, at)
}

/// Sixty lines of text: more than a record keeps of one end, the first line
/// `line 0: ...` and the last `line 59: ...`.
fn long_text() -> String {
    (0..60)
        .map(|n| {
            [
                "line ",
                &n.to_string(),
                ": what the report said, as the stream broke\n",
            ]
            .concat()
        })
        .collect()
}

/// The end of request `n`, whose stream broke during a call the server had
/// delivered whole, and reported no usage.
fn broken_end(n: u32) -> AgentEvent {
    AgentEvent::RequestEnd {
        n,
        ending: crate::RequestEnding::Failed,
        usage: model::Usage::default(),
        cache_reported: false,
        usage_reported: false,
        first_token_ms: Some(12),
        stop: None,
        broke: Some(crate::StreamBreak {
            code: Some("invalid_tool_call".to_string()),
            message: "Model output contains an unrecoverable tool call.".to_string(),
            calls: vec![crate::BrokenCall {
                name: "NAME".to_string(),
                args: r#"{"KEY": "VALUE"}"#.to_string(),
                bytes: 16,
            }],
        }),
    }
}

/// Replay `turns` of `live` into a fresh reducer from `recorded`.
fn replayed(live: &Held, turns: &[(&str, &str)], recorded: &Recorded) -> Held {
    let mut back = Held::new();
    for (at, (message, run)) in turns.iter().enumerate() {
        let answer = live.transcript.turn_view(at).unwrap().answer();
        assert!(
            back.transcript
                .replay_recorded((*message).to_string(), answer, run, recorded),
            "turn {at} reads back"
        );
    }
    back
}

//! A turn's trace kept on disk and read back (trace PR 4): a conversation of
//! every shape the trace draws, recorded as the session layer records it,
//! written and read as the record's lines, and replayed into a fresh
//! reducer, gives the same turns, trace and walk; what the record does not
//! keep by design is said not kept.

use std::sync::Arc;

use capabilities_core::{TraceFile, TraceLine};

use super::support::{ask_bash, end_ok, request_end, start_bash, start_read, text_delta, Held};
use crate::sent::{RequestSent, Source};
use crate::turn::trace::{NotKept, RecordWriter, Recorded, StepRef};
use crate::turn::{Block, Unstarted};
use crate::{AgentErrorSource, AgentEvent, ModelRef, NudgeKind};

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
            .extend(self.writer.turn_lines(&held.t, turn, run));
        self.blocks.resize(turn + 1, 0);
        self.blocks[turn] = held.t.turn_view(turn).unwrap().blocks.len();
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
        let n = held.t.turn_count();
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
    for (k, id) in ["f1", "f2", "f3", "f4", "f5", "f6"].into_iter().enumerate() {
        let k = u64::try_from(k).unwrap();
        fold.push((30 + k, start_read(id, &format!("src/{id}.rs"))));
        fold.push((40 + k, end_ok(id)));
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
    let n = held.t.turn_count();
    held.begin(at, "run it again");
    held.on(at + 5, &sent(1, "You are lulu, now longer.", true));
    held.on(at + 10, &request_end(1, 100, 5, 0, 8));
    held.on(at + 20, &ask_bash("y"));
    let asked = held.at(at + 400);
    held.t.answer_question(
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
    let n = held.t.turn_count();
    held.begin(at, "deny it");
    held.on(at + 5, &sent(1, "You are lulu, now longer.", true));
    held.on(at + 10, &request_end(1, 100, 5, 0, 8));
    held.on(at + 20, &ask_bash("z"));
    let denied = held.at(at + 300);
    held.t.answer_question(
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
        let answer = live.t.turn_view(at).unwrap().answer();
        assert!(
            back.t
                .replay_recorded((*message).to_string(), answer, run, recorded),
            "turn {at} reads back"
        );
    }
    back
}

#[test]
fn a_recorded_turn_reads_back_as_it_ran() {
    let mut rec = Rec::default();
    let (live, turns, end) = conversation(&mut rec);
    let recorded = rec.read();
    let back = replayed(&live, &turns, &recorded);
    let (now_live, now_back) = (live.at(end), back.at(end));
    let (trace_live, trace_back) = (live.t.trace_at(now_live), back.t.trace_at(now_back));
    assert_eq!(trace_live.turns.len(), turns.len());
    // The last turn's stream broke: its text keeps its last lines too, and
    // reads back with a line for what is between (its own test pins how);
    // every other turn reads back as it ran.
    let cut = turns.len() - 1;
    for at in 0..turns.len() {
        if at != cut {
            assert_eq!(
                said(&live, at, rec.blocks[at]),
                said(&back, at, rec.blocks[at]),
                "turn {at}'s blocks and what it says of itself"
            );
        }
        assert_eq!(
            format!("{:?}", trace_live.turns[at]),
            format!("{:?}", trace_back.turns[at]),
            "turn {at}'s trace"
        );
        assert!(!trace_back.turns[at].saved);
    }
    assert_eq!(
        format!("{:?}", trace_live.walk()),
        format!("{:?}", trace_back.walk())
    );
    // What each request was sent reads back too, for its page.
    assert_eq!(live.t.sent_with(1, 2), back.t.sent_with(1, 2));
    assert_eq!(
        format!("{:?}", live.t.sent_tail(2, 1)),
        format!("{:?}", back.t.sent_tail(2, 1))
    );
}

/// What the record does not keep by design is cut, and its page says so:
/// a long thought's rest, long arguments, a long output, an edit's diff.
#[test]
fn what_a_record_does_not_keep_is_said_not_kept() {
    let mut rec = Rec {
        writer: RecordWriter::new(capabilities_core::SessionLayout::under(
            std::path::Path::new(".lulu/sessions"),
            "s",
        )),
        ..Rec::default()
    };
    let mut held = Held::new();
    held.begin(0, "go");
    held.on(5, &sent(1, "You are lulu.", true));
    let long_thought: String = (0..50)
        .map(|n| ["thought line ", &n.to_string(), "\n"].concat())
        .collect();
    held.on(6, &thinking(&long_thought));
    held.on(10, &request_end(1, 100, 5, 0, 8));
    let args = serde_json::json!({ "command": "x".repeat(3_000) });
    held.on(
        20,
        &AgentEvent::ToolStart {
            name: "bash".to_string(),
            label: capabilities_core::tool_label("bash", &args),
            args,
            call_id: "big".to_string(),
        },
    );
    let output: String = (0..100)
        .map(|n| ["out ", &n.to_string(), "\n"].concat())
        .collect();
    let result = serde_json::json!({
        "code": "ok",
        "data": { "output": output, "exit": 0 },
        "summary": "saved to .lulu/sessions/s/tool-cache/r-big.txt",
    })
    .to_string();
    held.on(
        30,
        &AgentEvent::ToolEnd {
            call_id: "big".to_string(),
            result,
            held: None,
        },
    );
    held.on(40, &sent(2, "You are lulu.", true));
    held.on(50, &text_delta("Done."));
    held.on(60, &request_end(2, 100, 5, 0, 8));
    held.on(70, &done());
    held.on(80, &idle());
    rec.turn_ended(&held, 0, "r1");
    let back = replayed(&held, &[("go", "r1")], &rec.read());
    let view = back.t.turn_view(0).unwrap();
    let steps = crate::turn::trace::steps_of(0, view.blocks.iter().copied());
    let call = steps
        .iter()
        .find(|(_, step, _)| matches!(step, StepRef::Call(_)))
        .unwrap();
    assert_eq!(
        back.t.not_kept(&call.1),
        Some(&NotKept {
            text: false,
            args: true,
            output: true,
            spill: Some(".lulu/sessions/s/tool-cache/r-big.txt".to_string()),
        })
    );
    let Block::ToolCall { result, .. } = call.2 else {
        panic!("a call");
    };
    let size = crate::present::size(
        crate::turn::steps::present_step("bash"),
        false,
        result.as_deref().unwrap(),
    );
    assert_eq!(size, None, "a run that worked says no size, kept or not");
    let thought = steps
        .iter()
        .find(|(_, _, block)| matches!(block, Block::Thinking { .. }))
        .unwrap();
    assert!(back.t.not_kept(&thought.1).is_some_and(|kept| kept.text));
    // An ordinary turn keeps the first lines of a thought and no more: the
    // last lines are kept only where a stream broke.
    let Block::Thinking { text, .. } = thought.2 else {
        panic!("a thought");
    };
    assert!(text.contains("thought line 0"), "{text}");
    assert!(!text.contains("thought line 49"), "{text}");
    assert!(!text.contains("bytes not kept"), "{text}");
    // The trace is the same: what it draws is the log, kept whole.
    assert_eq!(
        format!("{:?}", held.t.trace_at(held.at(100)).turns[0]),
        format!("{:?}", back.t.trace_at(back.at(100)).turns[0]),
    );
}

/// A stream that broke during a call keeps, in the record, what it held: the
/// first and the last lines of its text with a line saying what lies between,
/// the call the server delivered, the server's own error, and its tokens as
/// not reported (never as a count of zero).
#[test]
fn a_broken_stream_keeps_its_two_ends_its_call_its_error_and_no_count() {
    let mut rec = Rec::default();
    let (live, turns, end) = conversation(&mut rec);
    let back = replayed(&live, &turns, &rec.read());
    let at = turns.len() - 1;
    let text = back
        .t
        .turn_view(at)
        .unwrap()
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::Text { text } => Some(text.clone()),
            _ => None,
        })
        .expect("the text the stream wrote");
    assert!(text.starts_with("line 0:"), "{text}");
    assert!(
        text.trim_end()
            .ends_with("line 59: what the report said, as the stream broke"),
        "{text}"
    );
    assert!(text.contains("bytes not kept"), "{text}");
    assert!(!text.contains("line 30:"), "the middle is not kept");

    let trace = back.t.trace_at(back.at(end));
    let turn = &trace.turns[at];
    let node = turn
        .nodes
        .iter()
        .find(|node| matches!(node.kind, crate::turn::trace::NodeKind::Request(_)))
        .expect("the request");
    let offset = chrono::FixedOffset::east_opt(0).unwrap();
    let facts = turn.request_facts(node, offset);
    let fact = |name: &str| facts.iter().find(|fact| fact.name == name).expect(name);
    assert_eq!(fact("Error code").value, "invalid_tool_call");
    assert!(fact("Error").value.contains("unrecoverable tool call"));
    assert_eq!(
        fact("Calls delivered").value,
        "NAME {\"KEY\": \"VALUE\"} · 16 bytes"
    );
    assert_eq!(fact("Tokens").value, "not reported");
    assert_eq!(fact("Tokens").tone, crate::turn::trace::FactTone::Quiet);
    let turn_facts = turn.turn_facts(offset);
    assert!(
        turn_facts
            .iter()
            .any(|fact| fact.name == "Tokens left out" && fact.value == "1 request reported none"),
        "{turn_facts:?}"
    );
    // Live and read back say the same of the request.
    let live_trace = live.t.trace_at(live.at(end));
    assert_eq!(
        format!("{:?}", live_trace.turns[at].nodes),
        format!("{:?}", turn.nodes)
    );
}

/// A record written before a request kept whether its server reported its
/// tokens and what its broken stream held (`trace-record-before-broken-stream
/// .jsonl`, this build's golden record as it was) is the same schema: it reads
/// back as its turns, none a turn with no record. Its requests carry no flag:
/// one that ended with zeros reads `not reported`, one with counts reads as a
/// count.
#[test]
fn a_record_written_before_the_broken_stream_fields_reads_back_as_its_turns() {
    let mut rec = Rec::default();
    let (live, turns, end) = conversation(&mut rec);
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden/trace-record-before-broken-stream.jsonl");
    let text = std::fs::read_to_string(path).unwrap();
    let mut lines: Vec<TraceLine> = text
        .lines()
        .map(|line| serde_json::from_str(line).expect("each line reads"))
        .collect();
    let recorded = Recorded::read(&TraceFile {
        lines: lines.clone(),
        skipped: 0,
    });
    let older = &turns[..turns.len() - 1];
    let back = replayed(&live, older, &recorded);
    let (trace_live, trace_back) = (live.t.trace_at(live.at(end)), back.t.trace_at(back.at(end)));
    for at in 0..older.len() {
        assert!(!trace_back.turns[at].saved, "turn {at} reads as recorded");
        assert_eq!(
            said(&live, at, rec.blocks[at]),
            said(&back, at, rec.blocks[at]),
            "turn {at}'s blocks"
        );
        assert_eq!(
            format!("{:?}", trace_live.turns[at]),
            format!("{:?}", trace_back.turns[at]),
            "turn {at}'s trace"
        );
    }
    // The second turn's request, written as a failed one that reported none.
    for line in &mut lines {
        if let capabilities_core::TraceEntry::Turn { run, body, .. } = &mut line.entry {
            if run == "r2" {
                let request = &mut body["log"]["requests"][0];
                assert!(request.get("usage_reported").is_none(), "an older record");
                request["ending"] = serde_json::json!("failed");
                request["usage"] = serde_json::json!({
                    "input_tokens": 0,
                    "output_tokens": 0,
                    "cache_read_tokens": 0,
                    "cache_creation_tokens": 0,
                });
            }
        }
    }
    let recorded = Recorded::read(&TraceFile { lines, skipped: 0 });
    let back = replayed(&live, older, &recorded);
    let trace = back.t.trace_at(back.at(end));
    let offset = chrono::FixedOffset::east_opt(0).unwrap();
    let tokens = |turn: usize| {
        let turn = &trace.turns[turn];
        let node = turn
            .nodes
            .iter()
            .find(|node| matches!(node.kind, crate::turn::trace::NodeKind::Request(_)))
            .expect("a request");
        let facts = turn.request_facts(node, offset);
        (
            facts.iter().any(|fact| fact.name == "Tokens in"),
            facts
                .iter()
                .any(|fact| fact.name == "Tokens" && fact.value == "not reported"),
        )
    };
    assert_eq!(tokens(0), (true, false), "counts read as a count");
    assert_eq!(tokens(1), (false, true), "zeros of a failed request do not");
    assert_eq!(
        trace.turns[1].unreported, 1,
        "it streamed, and no count came"
    );
    // The same request refused before any stream began (no first token, as
    // an overflow, an out-of-memory or an HTTP error is) leaves nothing out.
    let mut lines: Vec<TraceLine> = text
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    for line in &mut lines {
        if let capabilities_core::TraceEntry::Turn { run, body, .. } = &mut line.entry {
            if run == "r2" {
                let request = &mut body["log"]["requests"][0];
                request["ending"] = serde_json::json!("failed");
                request["first_token_ms"] = serde_json::Value::Null;
                request["usage"]["input_tokens"] = serde_json::json!(0);
                request["usage"]["output_tokens"] = serde_json::json!(0);
            }
        }
    }
    let recorded = Recorded::read(&TraceFile { lines, skipped: 0 });
    let back = replayed(&live, older, &recorded);
    assert_eq!(back.t.trace_at(back.at(end)).turns[1].unreported, 0);
}

/// A record that does not read, or holds another schema, or no turn of a
/// run, leaves that turn to be replayed as saved; nothing panics.
#[test]
fn a_bad_record_falls_back_turn_by_turn() {
    let mut rec = Rec::default();
    let (live, turns, _) = conversation(&mut rec);
    // The record of the second turn is garbage, and the third of a newer
    // schema.
    for line in &mut rec.lines {
        if let capabilities_core::TraceEntry::Turn { run, body, .. } = &mut line.entry {
            match run.as_str() {
                "r2" => *body = serde_json::json!({ "garbage": true }),
                "r3" => body["schema"] = serde_json::json!(99),
                _ => {}
            }
        }
    }
    let recorded = rec.read();
    let mut back = Held::new();
    for (at, (message, run)) in turns.iter().enumerate() {
        let answer = live.t.turn_view(at).unwrap().answer();
        if !back
            .t
            .replay_recorded((*message).to_string(), answer.clone(), run, &recorded)
        {
            back.t.replay_saved((*message).to_string(), answer);
        }
    }
    let trace = back.t.trace();
    let saved: Vec<bool> = trace.turns.iter().map(|turn| turn.saved).collect();
    assert_eq!(
        saved,
        [false, true, true, false, false, false, false, false]
    );
    // The turns after the ones that fell back read as they ran.
    let live_trace = live.t.trace();
    for at in 3..turns.len() {
        assert_eq!(
            format!("{:?}", live_trace.turns[at].nodes),
            format!("{:?}", trace.turns[at].nodes),
            "turn {at}"
        );
    }
    assert!(!recorded.holds("never"));
    // A turn the transcript no longer has is simply never asked for.
    assert!(recorded.holds("r1"));
}

/// What turn `at` of `held` holds and says of itself, its first `blocks`
/// blocks.
fn said(held: &Held, at: usize, blocks: usize) -> String {
    let view = held.t.turn_view(at).unwrap();
    format!(
        "{:?} {:?} {} {} {} {:?} {:?} {} {}",
        view.message,
        &view.blocks[..blocks.min(view.blocks.len())],
        view.steps,
        view.added,
        view.removed,
        view.elapsed_ms,
        view.problem,
        view.saved,
        view.summary
    )
}

/// One turn of `requests` requests, each thinking, then making `calls`
/// reads and writing a line, then the answer: what a turn adds to disk.
fn sized_turn(held: &mut Held, at: u64, requests: u32, calls: usize) {
    held.begin(at, "work on it");
    let mut ms = at;
    for n in 1..=requests {
        ms += 10;
        held.on(ms, &sent(n, "You are lulu.", true));
        held.on(
            ms + 1,
            &thinking("Look at the next file, then say what it does.\nMore."),
        );
        held.on(ms + 2, &text_delta("Reading the next files.\n"));
        held.on(ms + 3, &request_end(n, 9_000, 120, 8_000, 300));
        for k in 0..calls {
            let id = format!("call_{k}");
            held.on(ms + 4, &start_read(&id, &format!("src/module_{n}_{k}.rs")));
            held.on(
                ms + 5,
                &AgentEvent::ToolEnd {
                    call_id: id,
                    result: serde_json::json!({
                        "code": "ok",
                        "data": { "lines": 212, "excerpt": "fn main() {}\n".repeat(80) },
                    })
                    .to_string(),
                    held: None,
                },
            );
        }
        ms += 10;
    }
    held.on(ms + 1, &sent(requests + 1, "You are lulu.", true));
    held.on(ms + 2, &text_delta("It does what it says.\n\nAnd more."));
    held.on(ms + 3, &request_end(requests + 1, 9_000, 120, 8_000, 300));
    held.on(ms + 4, &done());
    held.on(ms + 5, &idle());
}

fn record_bytes(recorded_lines: &[TraceLine]) -> usize {
    recorded_lines
        .iter()
        .map(|line| serde_json::to_string(line).unwrap().len() + 1)
        .sum()
}

/// What a finished turn adds to disk, a typical one and a long one, and
/// that a session of 100 recorded turns opens fast: printed with
/// `--nocapture`, and held to a bound a slow machine meets.
#[test]
fn a_record_is_small_and_a_long_session_opens_fast() {
    let mut rec = Rec::default();
    let mut held = Held::new();
    sized_turn(&mut held, 0, 4, 2);
    rec.turn_ended(&held, 0, "typical");
    let first = record_bytes(&rec.lines);
    let versions = record_bytes(
        &rec.lines
            .iter()
            .filter(|line| matches!(line.entry, capabilities_core::TraceEntry::Version { .. }))
            .cloned()
            .collect::<Vec<_>>(),
    );
    let before = rec.lines.len();
    sized_turn(&mut held, 100_000, 4, 2);
    rec.turn_ended(&held, 1, "typical-2");
    let typical = record_bytes(&rec.lines[before..]);
    let before = rec.lines.len();
    sized_turn(&mut held, 200_000, 40, 2);
    rec.turn_ended(&held, 2, "long");
    let long = record_bytes(&rec.lines[before..]);
    eprintln!(
        "record: first turn {first} B ({versions} B of versions), typical turn {typical} B, long turn (40 requests, 80 calls) {long} B"
    );
    assert!(typical < 64 * 1024, "{typical}");
    assert!(long < 512 * 1024, "{long}");

    // A session of 100 recorded turns, opened.
    let mut rec = Rec::default();
    let mut held = Held::new();
    let runs: Vec<String> = (0..100).map(|n| format!("run-{n}")).collect();
    for (turn, run) in runs.iter().enumerate() {
        sized_turn(&mut held, u64::try_from(turn).unwrap() * 100_000, 4, 2);
        rec.turn_ended(&held, turn, run);
    }
    let text: String = rec
        .lines
        .iter()
        .map(|line| serde_json::to_string(line).unwrap() + "\n")
        .collect();
    let started = std::time::Instant::now();
    let lines = text
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    let recorded = Recorded::read(&TraceFile { lines, skipped: 0 });
    let mut back = Held::new();
    for (turn, run) in runs.iter().enumerate() {
        let answer = held.t.turn_view(turn).unwrap().answer();
        assert!(back
            .t
            .replay_recorded("work on it".into(), answer, run, &recorded));
    }
    let trace = back.t.trace();
    let took = started.elapsed();
    eprintln!(
        "open: 100 recorded turns, {} B on disk, read and drawn in {took:?}",
        text.len()
    );
    assert_eq!(trace.turns.len(), 100);
    assert!(took < std::time::Duration::from_secs(2), "{took:?}");
}

/// The record of the conversation of every shape, as this build writes it,
/// checked in at `tests/golden/trace-record.jsonl`.
fn golden_path() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/trace-record.jsonl")
}

/// The record's lines as written: a turn of every shape, its versions and
/// what came after it. Regenerate only on purpose, with
/// `UPDATE_GOLDEN=1 cargo test -p agent golden_record`, and read the diff:
/// a change here changes what every saved record on disk means, so it needs
/// a `RECORD_SCHEMA` bump, and a migration or an honest fallback (a turn of
/// another schema reads as unrecorded) with it.
#[test]
fn golden_record_is_what_this_build_writes() {
    let mut rec = Rec::default();
    conversation(&mut rec);
    let generated: String = rec
        .lines
        .iter()
        .map(|line| serde_json::to_string(line).unwrap() + "\n")
        .collect();
    capabilities_core::check_golden(&golden_path(), &generated).unwrap();
}

/// The checked-in record reads back as the turns it was written from: a
/// rename of any type a record holds (a node's status, a label's target, a
/// stop reason) breaks this test, rather than every saved record on disk
/// reading as unrecorded. A change here needs a `RECORD_SCHEMA` bump and a
/// migration or an honest fallback.
#[test]
fn golden_record_reads_back_as_the_turns_it_was_written_from() {
    let mut rec = Rec::default();
    let (live, turns, end) = conversation(&mut rec);
    let text = std::fs::read_to_string(golden_path()).unwrap();
    let lines: Vec<TraceLine> = text
        .lines()
        .map(|line| serde_json::from_str(line).expect("each line reads"))
        .collect();
    let recorded = Recorded::read(&TraceFile { lines, skipped: 0 });
    let back = replayed(&live, &turns, &recorded);
    assert_eq!(
        format!("{:?}", live.t.trace_at(live.at(end)).turns),
        format!("{:?}", back.t.trace_at(back.at(end)).turns)
    );
}

/// A record whose node ids do not hold together (a corrupted file: an id
/// below its turn's base, or one so large the ids would wrap) is a turn
/// with no record, never a panic.
#[test]
fn a_record_with_corrupted_ids_falls_back() {
    for corrupt in [u64::MAX - 1, 0] {
        let mut rec = Rec::default();
        let (live, turns, _) = conversation(&mut rec);
        for line in &mut rec.lines {
            if let capabilities_core::TraceEntry::Turn { run, body, .. } = &mut line.entry {
                if run == "r2" {
                    body["log"]["end"] = serde_json::json!(corrupt);
                }
            }
        }
        let recorded = rec.read();
        let mut back = Held::new();
        for (at, (message, run)) in turns.iter().enumerate() {
            let answer = live.t.turn_view(at).unwrap().answer();
            let read =
                back.t
                    .replay_recorded((*message).to_string(), answer.clone(), run, &recorded);
            assert_eq!(read, *run != "r2", "turn {run}");
            if !read {
                back.t.replay_saved((*message).to_string(), answer);
            }
        }
        assert_eq!(back.t.trace().turns.len(), turns.len());
    }
}

/// A turn of hundreds of calls with long results keeps a line no longer
/// than its own ceiling, and its pages say what it did not keep.
#[test]
fn a_huge_turn_keeps_a_bounded_line() {
    let mut rec = Rec::default();
    let mut held = Held::new();
    held.begin(0, "read everything");
    for n in 1..=60u32 {
        let ms = u64::from(n) * 100;
        held.on(ms, &sent(n, "You are lulu.", true));
        held.on(ms + 1, &request_end(n, 9_000, 120, 8_000, 300));
        for k in 0..10 {
            let id = format!("c{n}_{k}");
            held.on(ms + 2, &start_read(&id, &format!("src/f{n}_{k}.rs")));
            let result = serde_json::json!({
                "code": "ok",
                "data": {
                    "lines": 900,
                    "rows": (0..20).map(|row| format!("{row}: {}", "x".repeat(1_500))).collect::<Vec<_>>(),
                },
            })
            .to_string();
            held.on(
                ms + 3,
                &AgentEvent::ToolEnd {
                    call_id: id,
                    result,
                    held: None,
                },
            );
        }
    }
    held.on(10_000, &sent(61, "You are lulu.", true));
    held.on(10_001, &text_delta("Read them all."));
    held.on(10_002, &request_end(61, 9_000, 120, 8_000, 300));
    held.on(10_003, &done());
    held.on(10_004, &idle());
    rec.turn_ended(&held, 0, "huge");
    let turn_line = rec
        .lines
        .iter()
        .find(|line| matches!(line.entry, capabilities_core::TraceEntry::Turn { .. }))
        .unwrap();
    let bytes = serde_json::to_string(turn_line).unwrap().len();
    assert!(bytes <= crate::turn::trace::TURN_MAX_BYTES, "{bytes}");
    let back = replayed(&held, &[("read everything", "huge")], &rec.read());
    let view = back.t.turn_view(0).unwrap();
    let steps = crate::turn::trace::steps_of(0, view.blocks.iter().copied());
    // Every result here is the same, so the first call keeps it and the
    // second is its row.
    let (_, second, _) = steps
        .iter()
        .filter(|(_, step, _)| matches!(step, StepRef::Call(_)))
        .nth(1)
        .unwrap();
    assert!(back.t.not_kept(second).is_some_and(|kept| kept.output));
    assert_eq!(view.steps, 600);
}

/// The body of the turn line a record holds.
fn turn_body(rec: &Rec) -> serde_json::Value {
    rec.lines
        .iter()
        .find_map(|line| match &line.entry {
            capabilities_core::TraceEntry::Turn { body, .. } => Some(body.clone()),
            _ => None,
        })
        .expect("the turn is recorded")
}

/// The calls of a recorded body, in the order they ran.
fn recorded_calls(body: &serde_json::Value) -> Vec<serde_json::Value> {
    body["blocks"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|block| match block["block"].as_str() {
            Some("call") => vec![block.clone()],
            Some("steps") => block["steps"].as_array().unwrap().clone(),
            _ => Vec::new(),
        })
        .collect()
}

/// A result of about 30 KB whose rows say which call it is.
fn big_result(id: &str) -> String {
    serde_json::json!({
        "code": "ok",
        "data": {
            "lines": 900,
            "rows": (0..20).map(|row| format!("{id} row {row}: {}", "x".repeat(1_500))).collect::<Vec<_>>(),
        },
    })
    .to_string()
}

/// One call of a long turn: `id` reads `src/{id}.rs` and gets `result`.
fn read_call(held: &mut Held, ms: u64, id: &str, result: String) {
    held.on(ms, &start_read(id, &format!("src/{id}.rs")));
    held.on(
        ms + 1,
        &AgentEvent::ToolEnd {
            call_id: id.to_string(),
            result,
            held: None,
        },
    );
}

/// A turn too big for its line keeps the outputs that matter: the failed
/// call's, wherever it was, and the last calls'; the middle ones are rows.
#[test]
fn a_big_turn_keeps_the_output_of_a_failed_call_and_of_the_last_calls() {
    let mut rec = Rec::default();
    let mut held = Held::new();
    held.begin(0, "read everything");
    held.on(1, &sent(1, "You are lulu.", true));
    held.on(2, &request_end(1, 9_000, 120, 8_000, 300));
    for n in 0..60u64 {
        let id = format!("c{n}");
        let result = if n == 2 {
            serde_json::json!({
                "code": "error",
                "summary": "the build failed",
                "error": "error[E0308]: mismatched types\n --> src/lib.rs:9",
            })
            .to_string()
        } else {
            big_result(&id)
        };
        read_call(&mut held, 10 + n * 10, &id, result);
    }
    held.on(10_000, &text_delta("Read them."));
    held.on(10_001, &done());
    held.on(10_002, &idle());
    rec.turn_ended(&held, 0, "big");

    let body = turn_body(&rec);
    let bytes = serde_json::to_string(&body).unwrap().len();
    assert!(bytes <= crate::turn::trace::TURN_MAX_BYTES, "{bytes}");
    let calls = recorded_calls(&body);
    assert_eq!(calls.len(), 60);
    let result = |at: usize| calls[at]["result"].as_str().unwrap().to_string();
    assert!(
        result(2).contains("E0308"),
        "a failed call keeps its error: {}",
        result(2)
    );
    assert!(
        result(59).contains("c59 row 3"),
        "the last call keeps its rows"
    );
    assert!(
        !result(5).contains("row 3") && result(5).contains("\"code\":\"ok\""),
        "an old call that worked is its row: {}",
        result(5)
    );
}

/// A call whose output is what an earlier one printed says nothing new, so
/// it is the first to go; a turn that fits after that loses nothing else.
#[test]
fn a_repeated_output_goes_before_anything_else_does() {
    let mut rec = Rec::default();
    let mut held = Held::new();
    held.begin(0, "wait for the build");
    held.on(1, &sent(1, "You are lulu.", true));
    held.on(2, &request_end(1, 9_000, 120, 8_000, 300));
    for n in 0..30u64 {
        read_call(&mut held, 10 + n * 10, &format!("p{n}"), big_result("same"));
    }
    held.on(10_000, &text_delta("Still running."));
    held.on(10_001, &done());
    held.on(10_002, &idle());
    rec.turn_ended(&held, 0, "poll");

    let body = turn_body(&rec);
    let calls = recorded_calls(&body);
    assert!(calls[0]["result"].as_str().unwrap().contains("same row 3"));
    assert!(!calls[29]["result"].as_str().unwrap().contains("same row 3"));
    assert!(
        calls[29]["args"].is_object(),
        "the arguments are still kept"
    );
    assert!(
        body["log"]["requests"][0]["sent"].is_object(),
        "so is what the request was sent"
    );
}

/// A turn that failed has no footer and no totals of its own; the record
/// says what its requests spent, which is the part of it that cost.
#[test]
fn a_failed_turn_records_what_it_spent() {
    let mut rec = Rec::default();
    let mut held = Held::new();
    held.begin(0, "go on");
    held.on(1, &sent(1, "You are lulu.", true));
    held.on(2, &request_end(1, 9_000, 120, 8_000, 300));
    held.on(3, &sent(2, "You are lulu.", true));
    held.on(4, &request_end(2, 12_000, 80, 8_000, 300));
    held.on(
        5,
        &AgentEvent::Error {
            source: AgentErrorSource::Run,
            message: "the run hit its iteration cap".to_string(),
        },
    );
    held.on(6, &idle());
    rec.turn_ended(&held, 0, "failed");

    let body = turn_body(&rec);
    assert_eq!(body["log"]["totals"], serde_json::json!([21_000, 200]));
    assert_eq!(body["stats"]["in_tok"], 21_000);
    assert_eq!(body["stats"]["out_tok"], 200);
    assert_eq!(body["stats"]["unreported"], 0);
    // Read back, it is the turn it was.
    let back = replayed(&held, &[("go on", "failed")], &rec.read());
    assert_eq!(back.t.trace().turns[0].tokens_in, 21_000);
}

/// A turn that answered says what it spent in its footer already.
#[test]
fn an_answered_turn_writes_no_stats_of_its_own() {
    let mut rec = Rec::default();
    let mut held = Held::new();
    sized_turn(&mut held, 0, 1, 1);
    rec.turn_ended(&held, 0, "ok");
    assert!(turn_body(&rec).get("stats").is_none());
}

/// A turn with one call the run held back and one that failed with the same
/// words, recorded.
fn held_conversation(rec: &mut Rec) -> (Held, Vec<(&'static str, &'static str)>, u64) {
    let refusal = capabilities_core::error_envelope("repeated call: it was not run again.");
    let mut live = Held::new();
    live.begin(0, "read it");
    live.on(10, &super::support::request_start(1));
    live.on(500, &request_end(1, 900, 60, 0, 120));
    live.on(1_000, &start_read("held", "a.rs"));
    live.on(
        1_001,
        &AgentEvent::ToolEnd {
            call_id: "held".to_string(),
            result: refusal.clone(),
            held: Some(crate::Held::Repeated),
        },
    );
    live.on(1_100, &start_read("failed", "b.rs"));
    live.on(
        1_101,
        &AgentEvent::ToolEnd {
            call_id: "failed".to_string(),
            result: refusal,
            held: None,
        },
    );
    live.on(1_200, &text_delta("Done."));
    live.on(1_300, &done());
    live.on(1_301, &idle());
    rec.turn_ended(&live, 0, "r1");
    (live, vec![("read it", "r1")], 1_400)
}

/// The record keeps the kind in a field of its own, beside a status that an
/// older build reads as the failure it was: written only for a call that was
/// held (so every record written before it, and every call that ran, is
/// byte for byte what it was), and read back as held.
#[test]
fn a_held_call_is_recorded_beside_its_status_and_reads_back_held() {
    let mut rec = Rec::default();
    let (live, turns, end) = held_conversation(&mut rec);

    let body = rec
        .lines
        .iter()
        .find_map(|line| match &line.entry {
            capabilities_core::TraceEntry::Turn { body, .. } => Some(body.clone()),
            _ => None,
        })
        .expect("the turn is recorded");
    let call = |id: &str| {
        body["blocks"]
            .as_array()
            .unwrap()
            .iter()
            .find(|block| block["call_id"] == id)
            .unwrap_or_else(|| panic!("no block for {id}"))
            .clone()
    };
    assert_eq!(call("held")["held"], "repeated");
    assert_eq!(call("held")["status"], "error");
    // A call that failed writes no such field, as before.
    assert!(call("failed").get("held").is_none(), "{}", call("failed"));
    let logged = |id: &str| {
        body["log"]["calls"]
            .as_array()
            .unwrap()
            .iter()
            .find(|call| call["call_id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(logged("held")["held"], "repeated");
    assert!(logged("failed").get("held").is_none());
    assert_eq!(body["schema"], super::super::trace::RECORD_SCHEMA);

    let back = replayed(&live, &turns, &rec.read());
    let status = |t: &Held, id: &str| {
        t.t.turn_view(0)
            .unwrap()
            .blocks
            .iter()
            .find_map(|block| match block {
                Block::ToolCall {
                    call_id, status, ..
                } if call_id == id => Some(*status),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(
        status(&back, "held"),
        crate::turn::ToolStatus::Held(crate::Held::Repeated)
    );
    assert_eq!(status(&back, "failed"), crate::turn::ToolStatus::Error);
    let nodes = back.t.trace_at(back.at(end));
    let node = |id: &str| {
        nodes.turns[0]
            .nodes
            .iter()
            .find(|node| matches!(&node.kind, crate::turn::trace::NodeKind::Tool(f) if f.call.id == id))
            .unwrap()
            .status
    };
    assert_eq!(node("held"), crate::turn::trace::NodeStatus::Held);
    assert_eq!(node("failed"), crate::turn::trace::NodeStatus::Failed);
}

/// A record written before the field existed loads: the same turn without
/// it reads its refused call as the failure it was recorded as, and the
/// schema is still 1.
#[test]
fn a_record_without_the_held_field_still_loads() {
    let mut rec = Rec::default();
    let (live, turns, end) = held_conversation(&mut rec);
    for line in &mut rec.lines {
        if let capabilities_core::TraceEntry::Turn { body, .. } = &mut line.entry {
            for block in body["blocks"].as_array_mut().unwrap() {
                block.as_object_mut().unwrap().remove("held");
            }
            for call in body["log"]["calls"].as_array_mut().unwrap() {
                call.as_object_mut().unwrap().remove("held");
            }
        }
    }
    let back = replayed(&live, &turns, &rec.read());
    let view = back.t.turn_view(0).unwrap();
    let held = view
        .blocks
        .iter()
        .find_map(|block| match block {
            Block::ToolCall {
                call_id, status, ..
            } if call_id == "held" => Some(*status),
            _ => None,
        })
        .unwrap();
    assert_eq!(held, crate::turn::ToolStatus::Error);
    assert_eq!(
        back.t.trace_at(back.at(end)).turns[0]
            .nodes
            .iter()
            .filter(|node| node.status == crate::turn::trace::NodeStatus::Failed)
            .count(),
        2
    );
    assert_eq!(super::super::trace::RECORD_SCHEMA, 1);
}

/// What a frontend that replays the model's own history asks of the record:
/// which calls were held, by id.
#[test]
fn the_record_names_the_calls_it_held() {
    let mut rec = Rec::default();
    let _ = held_conversation(&mut rec);
    let held = rec.read().held_calls();
    assert_eq!(
        held.into_iter().collect::<Vec<_>>(),
        [("held".to_string(), crate::Held::Repeated)],
        "the failed call is not in it"
    );
    assert!(Recorded::default().held_calls().is_empty());
}

/// A record a later build wrote, with a kind of guard this build does not
/// know: the call stays the failure it was recorded as, and the turn's other
/// steps still load.
#[test]
fn a_record_with_a_kind_of_hold_this_build_does_not_know_still_loads() {
    let mut rec = Rec::default();
    let (live, turns, end) = held_conversation(&mut rec);
    for line in &mut rec.lines {
        if let capabilities_core::TraceEntry::Turn { body, .. } = &mut line.entry {
            for block in body["blocks"].as_array_mut().unwrap() {
                if block.get("held").is_some() {
                    block["held"] = "a_fifth_kind".into();
                }
            }
            for call in body["log"]["calls"].as_array_mut().unwrap() {
                if call.get("held").is_some() {
                    call["held"] = "a_fifth_kind".into();
                }
            }
        }
    }
    assert!(rec.read().held_calls().is_empty());
    let back = replayed(&live, &turns, &rec.read());
    let view = back.t.turn_view(0).expect("the turn is read, not dropped");
    let statuses: Vec<_> = view
        .blocks
        .iter()
        .filter_map(|block| match block {
            Block::ToolCall {
                call_id, status, ..
            } => Some((call_id.clone(), *status)),
            _ => None,
        })
        .collect();
    assert_eq!(
        statuses,
        [
            ("held".to_string(), crate::turn::ToolStatus::Error),
            ("failed".to_string(), crate::turn::ToolStatus::Error)
        ]
    );
    let failed = back.t.trace_at(back.at(end)).turns[0]
        .nodes
        .iter()
        .filter(|node| node.status == crate::turn::trace::NodeStatus::Failed)
        .count();
    assert_eq!(failed, 2);
}

/// A turn with no footer is over where it ended, and a record reads that
/// back: your `!cmd` printed after it is no more its work than it was live,
/// and a thought after its last step is.
#[test]
fn a_recorded_turn_without_a_footer_keeps_its_end() {
    let mut rec = Rec::default();
    let mut held = Held::new();
    // All at one instant: no time passed, no tokens counted, no footer.
    held.begin(0, "read it");
    held.on(0, &start_read("c1", "src/a.rs"));
    held.on(0, &end_ok("c1"));
    held.on(0, &thinking("that is the file"));
    held.on(0, &text_delta("It is a file."));
    held.on(
        0,
        &AgentEvent::Done {
            input_tokens: 0,
            output_tokens: 0,
        },
    );
    held.on(0, &idle());
    held.t.push(Block::ToolCall {
        call_id: "local-command-1".to_string(),
        name: crate::turn::LOCAL_RUN.to_string(),
        label: crate::shell::local_run_label("git status"),
        args: serde_json::json!({ "value": "git status" }),
        status: crate::turn::ToolStatus::Done,
        result: Some(r#"{"code":"ok","summary":"clean"}"#.to_string()),
        progress: crate::turn::Progress::default(),
        elapsed_ms: Some(30),
    });
    rec.turn_ended(&held, 0, "ok");

    let back = replayed(&held, &[("read it", "ok")], &rec.read());
    for (what, held) in [("live", &held), ("read back", &back)] {
        let turns = held.t.turns();
        let view = &turns[0];
        assert!(
            !view
                .blocks
                .iter()
                .any(|block| matches!(block, Block::Stats { .. })),
            "{what}: no footer"
        );
        assert_eq!(
            view.body,
            view.blocks.len() - 1,
            "{what}: the run is past its end"
        );
        assert!(
            matches!(
                view.work(),
                [Block::ToolCall { .. }, Block::Thinking { .. }]
            ),
            "{what}: {:?}",
            view.work()
        );
        assert_eq!(view.answer(), "It is a file.", "{what}");
        assert_eq!(view.steps, 1, "{what}");
    }
}

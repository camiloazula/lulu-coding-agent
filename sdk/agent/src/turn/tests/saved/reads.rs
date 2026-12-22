//! Saved-turn tests of reading a record back: as it ran, what it does not keep, old and bad ones.

use super::*;

#[test]
fn a_recorded_turn_reads_back_as_it_ran() {
    let mut rec = Rec::default();
    let (live, turns, end) = conversation(&mut rec);
    let recorded = rec.read();
    let back = replayed(&live, &turns, &recorded);
    let (now_live, now_back) = (live.at(end), back.at(end));
    let (trace_live, trace_back) = (
        live.transcript.trace_at(now_live),
        back.transcript.trace_at(now_back),
    );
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
    assert_eq!(
        live.transcript.sent_with(1, 2),
        back.transcript.sent_with(1, 2)
    );
    assert_eq!(
        format!("{:?}", live.transcript.sent_tail(2, 1)),
        format!("{:?}", back.transcript.sent_tail(2, 1))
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
    let view = back.transcript.turn_view(0).unwrap();
    let steps = crate::turn::trace::steps_of(0, view.blocks.iter().copied());
    let call = steps
        .iter()
        .find(|(_, step, _)| matches!(step, StepRef::Call(_)))
        .unwrap();
    assert_eq!(
        back.transcript.not_kept(&call.1),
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
    assert!(back
        .transcript
        .not_kept(&thought.1)
        .is_some_and(|kept| kept.text));
    // A thought keeps its first lines and its last, whatever became of its
    // request, and a line for what lies between.
    let Block::Thinking { text, .. } = thought.2 else {
        panic!("a thought");
    };
    assert!(text.contains("thought line 0"), "{text}");
    assert!(text.contains("thought line 49"), "{text}");
    assert!(!text.contains("thought line 25"), "{text}");
    assert!(text.contains("bytes not kept"), "{text}");
    // The trace is the same: what it draws is the log, kept whole.
    assert_eq!(
        format!("{:?}", held.transcript.trace_at(held.at(100)).turns[0]),
        format!("{:?}", back.transcript.trace_at(back.at(100)).turns[0]),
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
        .transcript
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

    let trace = back.transcript.trace_at(back.at(end));
    let turn = &trace.turns[at];
    let node = turn
        .nodes
        .iter()
        .find(|node| matches!(node.kind, crate::turn::trace::NodeKind::Request(_)))
        .expect("the request");
    let offset = chrono::FixedOffset::east_opt(0).unwrap();
    let facts = FactReader::at(turn, offset).request(node);
    let fact = |name: &str| facts.iter().find(|fact| fact.name == name).expect(name);
    assert_eq!(fact("Error code").value, "invalid_tool_call");
    assert!(fact("Error").value.contains("unrecoverable tool call"));
    assert_eq!(
        fact("Calls delivered").value,
        "NAME {\"KEY\": \"VALUE\"} · 16 bytes"
    );
    assert_eq!(fact("Tokens").value, "not reported");
    assert_eq!(fact("Tokens").tone, crate::turn::trace::FactTone::Quiet);
    let turn_facts = FactReader::at(turn, offset).turn();
    assert!(
        turn_facts
            .iter()
            .any(|fact| fact.name == "Tokens left out" && fact.value == "1 request reported none"),
        "{turn_facts:?}"
    );
    // Live and read back say the same of the request.
    let live_trace = live.transcript.trace_at(live.at(end));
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
    let (trace_live, trace_back) = (
        live.transcript.trace_at(live.at(end)),
        back.transcript.trace_at(back.at(end)),
    );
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
    let trace = back.transcript.trace_at(back.at(end));
    let offset = chrono::FixedOffset::east_opt(0).unwrap();
    let tokens = |turn: usize| {
        let turn = &trace.turns[turn];
        let node = turn
            .nodes
            .iter()
            .find(|node| matches!(node.kind, crate::turn::trace::NodeKind::Request(_)))
            .expect("a request");
        let facts = FactReader::at(turn, offset).request(node);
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
    assert_eq!(
        back.transcript.trace_at(back.at(end)).turns[1].unreported,
        0
    );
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
        let answer = live.transcript.turn_view(at).unwrap().answer();
        back.transcript
            .replay_turn((*message).to_string(), answer, Some(run), &recorded);
    }
    let trace = back.transcript.trace();
    let saved: Vec<bool> = trace.turns.iter().map(|turn| turn.saved).collect();
    assert_eq!(
        saved,
        [false, true, true, false, false, false, false, false]
    );
    // The turns after the ones that fell back read as they ran.
    let live_trace = live.transcript.trace();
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
    let view = held.transcript.turn_view(at).unwrap();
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

//! Saved-turn tests of the record's size, the golden record, and what a big turn keeps.

use super::*;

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
        for index in 0..calls {
            let id = format!("call_{index}");
            held.on(
                ms + 4,
                &start_read(&id, &format!("src/module_{n}_{index}.rs")),
            );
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
        let answer = held.transcript.turn_view(turn).unwrap().answer();
        assert!(back
            .transcript
            .replay_recorded("work on it".into(), answer, run, &recorded));
    }
    let trace = back.transcript.trace();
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
        format!("{:?}", live.transcript.trace_at(live.at(end)).turns),
        format!("{:?}", back.transcript.trace_at(back.at(end)).turns)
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
            let answer = live.transcript.turn_view(at).unwrap().answer();
            let read =
                back.transcript
                    .replay_turn((*message).to_string(), answer, Some(run), &recorded);
            assert_eq!(read, *run != "r2", "turn {run}");
        }
        assert_eq!(back.transcript.trace().turns.len(), turns.len());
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
        for index in 0..10 {
            let id = format!("c{n}_{index}");
            held.on(ms + 2, &start_read(&id, &format!("src/f{n}_{index}.rs")));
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
    let view = back.transcript.turn_view(0).unwrap();
    let steps = crate::turn::trace::steps_of(0, view.blocks.iter().copied());
    // Every result here is the same, so the first call keeps it and the
    // second is its row.
    let (_, second, _) = steps
        .iter()
        .filter(|(_, step, _)| matches!(step, StepRef::Call(_)))
        .nth(1)
        .unwrap();
    assert!(back
        .transcript
        .not_kept(second)
        .is_some_and(|kept| kept.output));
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
    assert_eq!(back.transcript.trace().turns[0].tokens_in, 21_000);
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

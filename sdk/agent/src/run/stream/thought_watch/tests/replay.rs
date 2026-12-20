//! Replaying a saved trace record through the watch, offline: what the
//! thinking policy (which cuts) and the reply policy (which only records)
//! make of each whole thought in it, to tune the thresholds on real data
//! (`just thought-watch`).

use serde_json::Value;

use super::*;

/// The environment variable that names the record to replay.
const RECORD_VARIABLE: &str = "THOUGHT_WATCH_RECORD";

/// Every thought a trace record holds whole, in the order of its lines: the
/// versions kept as a thought of their own, and the thoughts of a turn's
/// blocks that were not cut. (A thought only kept at its ends is not
/// replayed: there is nothing to read of it.) Each is returned with where
/// the record held it.
pub(super) fn thoughts_of(record: &str) -> Vec<(String, String)> {
    let mut thoughts = Vec::new();
    for (number, line) in record.lines().enumerate() {
        let Ok(line) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let at = format!("line {}", number + 1);
        match line.get("kind").and_then(Value::as_str) {
            Some("version") => {
                if let Some(thought) = line["body"].get("thought").and_then(Value::as_str) {
                    thoughts.push((format!("{at}, kept whole"), thought.to_string()));
                }
            }
            Some("turn") => {
                let blocks = line["body"]["blocks"].as_array().into_iter().flatten();
                for (block, found) in blocks.enumerate() {
                    let whole = found["block"] == "thinking" && found["cut"] == false;
                    if let (true, Some(text)) = (whole, found["text"].as_str()) {
                        thoughts.push((format!("{at}, block {block}"), text.to_string()));
                    }
                }
            }
            _ => {}
        }
    }
    thoughts
}

/// What both policies make of one thought.
fn replayed(text: &str) -> String {
    let mut watch = ThoughtWatch::new();
    let mut cut = None;
    let mut fed = 0;
    for piece in pieces(text, 64) {
        fed += piece.len();
        if let Some(keep) = watch.feed(piece) {
            let rule = watch.fired().map(|hit| hit.rule);
            cut = Some((keep, fed, rule));
            break;
        }
    }
    let raw = |policy: StalePolicy| peak_under(policy, text);
    let open = StalePolicy {
        needs_nothing_new: false,
        ..StalePolicy::THINKING
    };
    let thinking = match cut {
        Some((keep, fed, rule)) => format!("CUT at {fed} ({rule:?}), kept {keep}"),
        None => "not cut".to_string(),
    };
    format!(
        "{:7} bytes; thinking: {thinking}, judged peak {}%, peak without the second condition {}%; reply: peak {}%{}",
        text.len(),
        raw(StalePolicy::THINKING),
        raw(open),
        raw(StalePolicy::REPLY),
        if raw(StalePolicy::REPLY) >= StalePolicy::REPLY.percent {
            " (would fire)"
        } else {
            ""
        }
    )
}

/// The thoughts of the golden record are read back, those kept whole and
/// those kept uncut.
#[test]
fn a_record_gives_back_its_whole_thoughts() {
    let golden =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/trace-record.jsonl");
    let record = std::fs::read_to_string(golden).expect("the golden record");
    let thoughts = thoughts_of(&record);
    assert!(
        thoughts
            .iter()
            .any(|(_, text)| text == "Say hello.\nThen stop."),
        "{thoughts:?}"
    );
    let version = r#"{"v":1,"kind":"version","key":"k","body":{"thought":"a whole one"}}"#;
    assert_eq!(
        thoughts_of(&format!("{version}\nnot json\n")),
        [("line 1, kept whole".to_string(), "a whole one".to_string())]
    );
}

/// Both policies over every whole thought of the record named by
/// `THOUGHT_WATCH_RECORD` (a `.trace` file of a session), printed one to a
/// line. Run by hand: `just thought-watch`.
#[test]
#[ignore = "reads the record named by THOUGHT_WATCH_RECORD; run by hand with `just thought-watch`"]
fn a_saved_record_run_through_the_thought_watch() {
    let path = std::env::var(RECORD_VARIABLE)
        .unwrap_or_else(|_| panic!("set {RECORD_VARIABLE} to the trace record to replay"));
    let record = std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{path}: {error}"));
    let thoughts = thoughts_of(&record);
    println!("{path}: {} whole thoughts", thoughts.len());
    for (at, text) in &thoughts {
        println!("{at}: {}", replayed(text));
    }
}
